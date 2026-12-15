//! 网络共享设置：SMB 共享/用户、NFS 导出（nfs-ganesha）、远程 SMB/NFS 挂载
pub mod mounts;
pub mod nfs;
pub mod smb;

use axum::{
    Json,
    http::StatusCode,
    response::{IntoResponse, Response},
};
use std::path::{Path, PathBuf};
use std::time::Duration;
use tokio::process::Command;
use tokio::sync::Mutex;

use crate::{AppState, files::FileError};

#[derive(Debug)]
pub enum ShareError {
    BadRequest(String),
    NotFound(String),
    Conflict(String),
    Forbidden,
    Internal(String),
    /// 外部命令（mount/systemctl 等）执行失败
    Upstream(String),
}

impl IntoResponse for ShareError {
    fn into_response(self) -> Response {
        let (status, message): (StatusCode, String) = match self {
            ShareError::BadRequest(m) => (StatusCode::BAD_REQUEST, m),
            ShareError::NotFound(m) => (StatusCode::NOT_FOUND, m),
            ShareError::Conflict(m) => (StatusCode::CONFLICT, m),
            ShareError::Forbidden => (StatusCode::FORBIDDEN, "非法路径".into()),
            ShareError::Internal(m) => {
                tracing::error!("共享设置内部错误: {m}");
                (StatusCode::INTERNAL_SERVER_ERROR, m)
            }
            ShareError::Upstream(m) => (StatusCode::BAD_GATEWAY, m),
        };
        (status, Json(serde_json::json!({ "error": message }))).into_response()
    }
}

impl From<FileError> for ShareError {
    fn from(e: FileError) -> Self {
        match e {
            FileError::NotFound => ShareError::NotFound("路径不存在".into()),
            FileError::Forbidden => ShareError::Forbidden,
            FileError::NotADirectory => ShareError::BadRequest("不是目录".into()),
            FileError::BadRequest(m) => ShareError::BadRequest(m),
            FileError::InvalidName => ShareError::BadRequest("非法名称".into()),
            FileError::AlreadyExists => ShareError::Conflict("同名条目已存在".into()),
            FileError::Io(e) => ShareError::Internal(format!("文件 IO 错误: {e}")),
        }
    }
}

/// 校验短名（共享名 / 导出名 / 挂载名）：字母数字开头，仅允许 `._-`，≤32 字符。
pub(crate) fn validate_slug(name: &str, what: &str) -> Result<(), ShareError> {
    let valid = !name.is_empty()
        && name.len() <= 32
        && name.as_bytes()[0].is_ascii_alphanumeric()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b == b'.');
    if valid {
        Ok(())
    } else {
        Err(ShareError::BadRequest(format!(
            "非法{what}：需以字母或数字开头，仅允许字母/数字/._-，且不超过 32 字符"
        )))
    }
}

static WRITE_LOCK: std::sync::OnceLock<Mutex<()>> = std::sync::OnceLock::new();

/// 配置写操作串行化（SMB/NFS/远程挂载共用，避免并发改写配置文件）。
pub(crate) fn write_lock() -> &'static Mutex<()> {
    WRITE_LOCK.get_or_init(|| Mutex::new(()))
}

pub(crate) fn data_root(state: &AppState) -> Result<PathBuf, ShareError> {
    state
        .data_dir
        .canonicalize()
        .map_err(|e| ShareError::Internal(format!("数据目录不可用: {e}")))
}

/// 把用户输入的相对路径解析为（规范相对路径, 绝对路径），要求目录存在且在数据目录内。
pub(crate) fn resolve_share_dir(
    state: &AppState,
    input: &str,
) -> Result<(String, PathBuf), ShareError> {
    let p = input.trim();
    if p.contains('\0') || p.contains('\n') || p.contains('\r') {
        return Err(ShareError::BadRequest("路径包含非法字符".into()));
    }
    if p.starts_with('/') {
        return Err(ShareError::BadRequest(
            "路径必须是相对数据目录的相对路径".into(),
        ));
    }
    let p = p.trim_end_matches('/');
    let root = data_root(state)?;
    if p.is_empty() {
        return Ok((String::new(), root));
    }
    if p.split('/').any(|seg| seg.is_empty() || seg == "." || seg == "..") {
        return Err(ShareError::Forbidden);
    }
    let abs = crate::files::resolve(&root, p)?;
    let meta = std::fs::metadata(&abs)
        .map_err(|_| ShareError::NotFound("路径不存在".into()))?;
    if !meta.is_dir() {
        return Err(ShareError::BadRequest("共享路径必须是目录".into()));
    }
    let rel = abs
        .strip_prefix(&root)
        .map_err(|_| ShareError::Forbidden)?
        .to_string_lossy()
        .to_string();
    Ok((rel, abs))
}

/// 把 config 中的绝对路径还原为相对数据目录的路径。
pub(crate) fn rel_from_abs(root: &Path, abs: &str) -> Result<String, ShareError> {
    let raw = PathBuf::from(abs);
    let path = raw.canonicalize().unwrap_or(raw);
    if path == root {
        return Ok(String::new());
    }
    path.strip_prefix(root)
        .map(|r| r.to_string_lossy().to_string())
        .map_err(|_| ShareError::Internal(format!("配置中的路径不在数据目录内: {abs}")))
}

pub(crate) struct CmdOutput {
    pub ok: bool,
    pub stdout: String,
    pub stderr: String,
}

impl CmdOutput {
    /// 失败时拼出一段可读的错误说明（stderr 优先，其次 stdout）。
    pub fn failure_message(&self) -> String {
        let detail = if !self.stderr.is_empty() {
            &self.stderr
        } else {
            &self.stdout
        };
        detail.lines().take(6).collect::<Vec<_>>().join("；")
    }
}

/// 执行外部命令（带超时与 stdin 支持）。
pub(crate) async fn run_cmd(
    program: &str,
    args: &[&str],
    stdin: Option<&str>,
    envs: &[(&str, &str)],
    timeout_secs: u64,
) -> Result<CmdOutput, ShareError> {
    use std::process::Stdio;
    use tokio::io::AsyncWriteExt;

    let mut cmd = Command::new(program);
    cmd.args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| ShareError::Internal(format!("执行 {program} 失败: {e}")))?;
    if let Some(input) = stdin
        && let Some(mut sin) = child.stdin.take()
    {
        let _ = sin.write_all(input.as_bytes()).await;
    }
    let out = tokio::time::timeout(Duration::from_secs(timeout_secs), child.wait_with_output())
        .await
        .map_err(|_| ShareError::Upstream(format!("命令 {program} 执行超时（{timeout_secs}s）")))?
        .map_err(|e| ShareError::Internal(format!("等待 {program} 失败: {e}")))?;
    Ok(CmdOutput {
        ok: out.status.success(),
        stdout: String::from_utf8_lossy(&out.stdout).trim().to_string(),
        stderr: String::from_utf8_lossy(&out.stderr).trim().to_string(),
    })
}

/// systemd 服务状态（active/inactive/failed/unknown）。
pub(crate) async fn service_state(name: &str) -> String {
    match run_cmd("systemctl", &["is-active", name], None, &[], 5).await {
        Ok(o) => {
            let s = if o.stdout.is_empty() {
                o.stderr
            } else {
                o.stdout
            };
            if s.is_empty() { "unknown".into() } else { s }
        }
        Err(_) => "unknown".into(),
    }
}

/// 原子写入文本文件（同目录临时文件 + rename），并设置权限。
pub(crate) async fn write_atomic(path: &Path, content: &str, mode: u32) -> Result<(), ShareError> {
    use std::os::unix::fs::PermissionsExt;
    let parent = path
        .parent()
        .ok_or_else(|| ShareError::Internal("配置文件路径无父目录".into()))?;
    tokio::fs::create_dir_all(parent)
        .await
        .map_err(|e| ShareError::Internal(format!("创建目录失败: {e}")))?;
    let tmp = parent.join(format!(
        ".{}.tmp-{}",
        path.file_name().and_then(|n| n.to_str()).unwrap_or("den"),
        std::process::id()
    ));
    tokio::fs::write(&tmp, content)
        .await
        .map_err(|e| ShareError::Internal(format!("写入配置失败: {e}")))?;
    tokio::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(mode))
        .await
        .map_err(|e| ShareError::Internal(format!("设置权限失败: {e}")))?;
    tokio::fs::rename(&tmp, path)
        .await
        .map_err(|e| ShareError::Internal(format!("替换配置失败: {e}")))?;
    Ok(())
}
