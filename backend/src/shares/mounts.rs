//! 远程 SMB/NFS 挂载：挂到 <数据目录>/<DEN_MOUNTS_BASE>/<name>，在文件页直接访问
use axum::{
    Json,
    extract::{Path as AxumPath, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use super::{ShareError, data_root, run_cmd, validate_slug, write_atomic, write_lock};
use crate::AppState;

#[derive(Serialize, Deserialize, Clone, Debug)]
struct StoredMount {
    name: String,
    /// "smb" | "nfs"
    protocol: String,
    host: String,
    remote_path: String,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    read_only: bool,
}

#[derive(Deserialize)]
pub struct MountInput {
    /// 新建时必填；更新时忽略（以 URL 中的名称为准）
    pub name: Option<String>,
    pub protocol: String,
    pub host: String,
    pub remote_path: String,
    #[serde(default)]
    pub username: Option<String>,
    /// None = 更新时保留原密码；Some("") = 清空
    #[serde(default)]
    pub password: Option<String>,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Serialize)]
pub struct MountInfo {
    pub name: String,
    pub protocol: String,
    pub host: String,
    pub remote_path: String,
    pub username: String,
    pub has_password: bool,
    pub read_only: bool,
    pub mounted: bool,
    /// 相对数据目录的挂载点路径（文件页可访问）
    pub mount_point: String,
}

#[derive(Serialize)]
pub struct MountsResponse {
    /// 挂载根目录（相对数据目录）
    pub base: String,
    pub mounts: Vec<MountInfo>,
}

fn validate_host(host: &str) -> Result<String, ShareError> {
    let h = host.trim();
    if h.is_empty() || h.len() > 255 {
        return Err(ShareError::BadRequest(
            "主机地址不能为空且不超过 255 字符".into(),
        ));
    }
    if h.starts_with('-')
        || h.chars().any(|c| {
            c.is_whitespace()
                || matches!(c, '/' | '\\' | '@' | ',' | '\0' | '\n' | '\r')
                || !(c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']' | '_'))
        })
    {
        return Err(ShareError::BadRequest(format!(
            "非法主机地址: {h}（示例：192.168.6.10 或 nas.local）"
        )));
    }
    Ok(h.to_string())
}

fn validate_remote_path(protocol: &str, path: &str) -> Result<String, ShareError> {
    let p = path.trim();
    if p.is_empty() || p.contains(['\0', '\n', '\r']) {
        return Err(ShareError::BadRequest("远程路径不能为空且含非法字符".into()));
    }
    if protocol == "smb" {
        if p.len() > 128 || p.contains(['/', '\\']) {
            return Err(ShareError::BadRequest(
                "SMB 远程路径填写共享名（不能包含 / 或 \\）".into(),
            ));
        }
        return Ok(p.to_string());
    }
    if !p.starts_with('/') {
        return Err(ShareError::BadRequest(
            "NFS 远程路径需以 / 开头（如 /nas_data）".into(),
        ));
    }
    if p.len() > 1024 {
        return Err(ShareError::BadRequest("NFS 远程路径过长".into()));
    }
    Ok(p.to_string())
}

fn validate_protocol(input: &str) -> Result<String, ShareError> {
    match input.trim().to_ascii_lowercase().as_str() {
        "smb" | "cifs" | "smb3" => Ok("smb".into()),
        "nfs" | "nfs3" | "nfs4" => Ok("nfs".into()),
        _ => Err(ShareError::BadRequest(
            "协议仅支持 smb 或 nfs".into(),
        )),
    }
}

fn build_stored(
    input: &MountInput,
    name: &str,
    existing: Option<&StoredMount>,
) -> Result<StoredMount, ShareError> {
    let protocol = validate_protocol(&input.protocol)?;
    let host = validate_host(&input.host)?;
    let remote_path = validate_remote_path(&protocol, &input.remote_path)?;
    let (username, password) = if protocol == "smb" {
        let username = input
            .username
            .as_deref()
            .map(str::trim)
            .unwrap_or_else(|| existing.map(|e| e.username.as_str()).unwrap_or(""))
            .to_string();
        let password = match &input.password {
            Some(p) => p.clone(),
            None => existing.map(|e| e.password.clone()).unwrap_or_default(),
        };
        if username.len() > 128 || username.contains(['\0', '\n', '\r', '=']) {
            return Err(ShareError::BadRequest("非法 SMB 用户名".into()));
        }
        if password.len() > 256 || password.contains(['\0', '\n', '\r']) {
            return Err(ShareError::BadRequest("非法 SMB 密码".into()));
        }
        if username.is_empty() && !password.is_empty() {
            return Err(ShareError::BadRequest(
                "填写密码时必须同时填写用户名（访客挂载请清空两者）".into(),
            ));
        }
        (username, password)
    } else {
        (String::new(), String::new())
    };
    Ok(StoredMount {
        name: name.to_string(),
        protocol,
        host,
        remote_path,
        username,
        password,
        read_only: input.read_only,
    })
}

fn decode_mount_path(s: &str) -> String {
    s.replace("\\040", " ")
        .replace("\\011", "\t")
        .replace("\\012", "\n")
        .replace("\\134", "\\")
}

fn is_mounted(mp: &Path) -> bool {
    let target = mp.to_string_lossy().to_string();
    let Ok(content) = std::fs::read_to_string("/proc/self/mountinfo") else {
        return false;
    };
    for line in content.lines() {
        if let Some(field) = line.split(' ').nth(4)
            && decode_mount_path(field) == target
        {
            return true;
        }
    }
    false
}

fn mount_point(state: &AppState, name: &str) -> Result<PathBuf, ShareError> {
    let root = data_root(state)?;
    Ok(root.join(&state.mounts_base).join(name))
}

fn mount_rel(state: &AppState, name: &str) -> String {
    if state.mounts_base.is_empty() {
        name.to_string()
    } else {
        format!("{}/{name}", state.mounts_base)
    }
}

fn cred_path(state: &AppState, name: &str) -> PathBuf {
    let parent = state
        .remote_mounts_file
        .parent()
        .unwrap_or_else(|| Path::new("/etc/den"));
    parent.join(format!(".den-cifs-{name}.cred"))
}

async fn load_mounts(state: &AppState) -> Result<Vec<StoredMount>, ShareError> {
    match tokio::fs::read_to_string(&state.remote_mounts_file).await {
        Ok(content) => serde_json::from_str::<Vec<StoredMount>>(&content)
            .map_err(|e| ShareError::Internal(format!("远程挂载配置损坏: {e}"))),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(ShareError::Internal(format!("读取远程挂载配置失败: {e}"))),
    }
}

async fn save_mounts(state: &AppState, mounts: &[StoredMount]) -> Result<(), ShareError> {
    let json = serde_json::to_string_pretty(mounts)
        .map_err(|e| ShareError::Internal(format!("序列化远程挂载配置失败: {e}")))?;
    write_atomic(&state.remote_mounts_file, &format!("{json}\n"), 0o600).await
}

fn to_info(state: &AppState, m: &StoredMount) -> MountInfo {
    let mp = mount_point(state, &m.name).unwrap_or_default();
    MountInfo {
        name: m.name.clone(),
        protocol: m.protocol.clone(),
        host: m.host.clone(),
        remote_path: m.remote_path.clone(),
        username: m.username.clone(),
        has_password: !m.password.is_empty(),
        read_only: m.read_only,
        mounted: !mp.as_os_str().is_empty() && is_mounted(&mp),
        mount_point: mount_rel(state, &m.name),
    }
}

async fn do_mount(state: &AppState, m: &StoredMount) -> Result<(), ShareError> {
    let mp = mount_point(state, &m.name)?;
    if is_mounted(&mp) {
        return Ok(());
    }
    let base = data_root(state)?.join(&state.mounts_base);
    tokio::fs::create_dir_all(&base)
        .await
        .map_err(|e| ShareError::Internal(format!("创建挂载根目录失败: {e}")))?;
    tokio::fs::create_dir_all(&mp)
        .await
        .map_err(|e| ShareError::Internal(format!("创建挂载点失败: {e}")))?;
    let mp_s = mp.to_string_lossy().to_string();
    let envs = [("LIBMOUNT_FORCE_MOUNT2", "always")];
    let out = if m.protocol == "smb" {
        let mut opts = if m.username.is_empty() {
            "guest".to_string()
        } else {
            let cred = cred_path(state, &m.name);
            let body = format!("username={}\npassword={}\n", m.username, m.password);
            write_atomic(&cred, &body, 0o600).await?;
            format!("credentials={}", cred.to_string_lossy())
        };
        opts.push_str(",iocharset=utf8,file_mode=0664,dir_mode=0775,uid=0,gid=0,noserverino");
        if m.read_only {
            opts.push_str(",ro");
        }
        let unc = format!("//{}/{}", m.host, m.remote_path);
        run_cmd(
            "mount",
            &["-t", "cifs", &unc, &mp_s, "-o", &opts],
            None,
            &envs,
            25,
        )
        .await?
    } else {
        let mut opts = String::from("soft,timeo=30,retrans=2,proto=tcp");
        if m.read_only {
            opts.push_str(",ro");
        }
        let src = format!("{}:{}", m.host, m.remote_path);
        run_cmd(
            "mount",
            &["-t", "nfs", "-o", &opts, &src, &mp_s],
            None,
            &envs,
            25,
        )
        .await?
    };
    if !out.ok {
        return Err(ShareError::Upstream(format!(
            "挂载 {} 失败: {}",
            m.name,
            out.failure_message()
        )));
    }
    Ok(())
}

async fn do_unmount(state: &AppState, m: &StoredMount) -> Result<(), ShareError> {
    let mp = mount_point(state, &m.name)?;
    if !is_mounted(&mp) {
        return Ok(());
    }
    let mp_s = mp.to_string_lossy().to_string();
    let out = run_cmd("umount", &[&mp_s], None, &[], 15).await?;
    if !out.ok {
        return Err(ShareError::Conflict(format!(
            "卸载 {} 失败（可能仍被占用）: {}",
            m.name,
            out.failure_message()
        )));
    }
    Ok(())
}

/// GET /api/shares/mounts
pub async fn list(State(s): State<AppState>) -> Result<Json<MountsResponse>, ShareError> {
    let mounts = load_mounts(&s).await?;
    Ok(Json(MountsResponse {
        base: s.mounts_base.clone(),
        mounts: mounts.iter().map(|m| to_info(&s, m)).collect(),
    }))
}

/// POST /api/shares/mounts —— 保存配置并尝试挂载
pub async fn create(
    State(s): State<AppState>,
    Json(input): Json<MountInput>,
) -> Result<(StatusCode, Json<MountInfo>), ShareError> {
    let _guard = write_lock().lock().await;
    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .ok_or_else(|| ShareError::BadRequest("缺少挂载名".into()))?;
    validate_slug(name, "挂载名")?;
    let stored = build_stored(&input, name, None)?;
    let mut mounts = load_mounts(&s).await?;
    if mounts.iter().any(|m| m.name.eq_ignore_ascii_case(name)) {
        return Err(ShareError::Conflict(format!("挂载 {name} 已存在")));
    }
    mounts.push(stored.clone());
    save_mounts(&s, &mounts).await?;
    if let Err(e) = do_mount(&s, &stored).await {
        let msg = match e {
            ShareError::Upstream(m) => m,
            ShareError::Internal(m) => m,
            other => format!("{other:?}"),
        };
        return Err(ShareError::Upstream(format!("配置已保存，但{msg}")));
    }
    Ok((StatusCode::CREATED, Json(to_info(&s, &stored))))
}

/// PUT /api/shares/mounts/{name}
pub async fn update(
    State(s): State<AppState>,
    AxumPath(name): AxumPath<String>,
    Json(input): Json<MountInput>,
) -> Result<Json<MountInfo>, ShareError> {
    let _guard = write_lock().lock().await;
    let mut mounts = load_mounts(&s).await?;
    let idx = mounts
        .iter()
        .position(|m| m.name == name)
        .ok_or_else(|| ShareError::NotFound(format!("挂载 {name} 不存在")))?;
    do_unmount(&s, &mounts[idx]).await?;
    let updated = build_stored(&input, &name, Some(&mounts[idx]))?;
    mounts[idx] = updated.clone();
    save_mounts(&s, &mounts).await?;
    if let Err(e) = do_mount(&s, &updated).await {
        let msg = match e {
            ShareError::Upstream(m) => m,
            ShareError::Internal(m) => m,
            other => format!("{other:?}"),
        };
        return Err(ShareError::Upstream(format!("配置已保存，但{msg}")));
    }
    Ok(Json(to_info(&s, &updated)))
}

/// DELETE /api/shares/mounts/{name}
pub async fn delete(
    State(s): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Result<StatusCode, ShareError> {
    let _guard = write_lock().lock().await;
    let mut mounts = load_mounts(&s).await?;
    let idx = mounts
        .iter()
        .position(|m| m.name == name)
        .ok_or_else(|| ShareError::NotFound(format!("挂载 {name} 不存在")))?;
    let target = mounts.remove(idx);
    do_unmount(&s, &target).await?;
    save_mounts(&s, &mounts).await?;
    let _ = tokio::fs::remove_file(cred_path(&s, &name)).await;
    if let Ok(mp) = mount_point(&s, &name) {
        let _ = tokio::fs::remove_dir(&mp).await;
    }
    // 最后一个远程挂载删除后，顺手清理空的挂载根目录
    if mounts.is_empty()
        && let Ok(base) = data_root(&s)
    {
        let _ = tokio::fs::remove_dir(base.join(&s.mounts_base)).await;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// POST /api/shares/mounts/{name}/mount
pub async fn mount_one(
    State(s): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Result<Json<MountInfo>, ShareError> {
    let _guard = write_lock().lock().await;
    let mounts = load_mounts(&s).await?;
    let m = mounts
        .iter()
        .find(|m| m.name == name)
        .ok_or_else(|| ShareError::NotFound(format!("挂载 {name} 不存在")))?;
    do_mount(&s, m).await?;
    Ok(Json(to_info(&s, m)))
}

/// POST /api/shares/mounts/{name}/unmount
pub async fn unmount_one(
    State(s): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Result<StatusCode, ShareError> {
    let _guard = write_lock().lock().await;
    let mounts = load_mounts(&s).await?;
    let m = mounts
        .iter()
        .find(|m| m.name == name)
        .ok_or_else(|| ShareError::NotFound(format!("挂载 {name} 不存在")))?;
    do_unmount(&s, m).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// 启动时自动重挂已配置的远程挂载（失败只记录日志，不阻塞服务）。
pub async fn automount(state: AppState) {
    let mounts = match load_mounts(&state).await {
        Ok(m) => m,
        Err(e) => {
            tracing::warn!("读取远程挂载配置失败，跳过自动挂载: {e:?}");
            return;
        }
    };
    if mounts.is_empty() {
        return;
    }
    for m in mounts {
        match mount_point(&state, &m.name) {
            Ok(mp) if is_mounted(&mp) => continue,
            _ => {}
        }
        match do_mount(&state, &m).await {
            Ok(()) => tracing::info!("自动挂载 {} 成功", m.name),
            Err(e) => tracing::warn!("自动挂载 {} 失败: {e:?}", m.name),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn base_input() -> MountInput {
        MountInput {
            name: Some("nas".into()),
            protocol: "smb".into(),
            host: "192.168.6.10".into(),
            remote_path: "share".into(),
            username: Some("user".into()),
            password: Some("secret".into()),
            read_only: false,
        }
    }

    #[test]
    fn host_and_protocol_validation() {
        assert_eq!(validate_host("192.168.6.10").unwrap(), "192.168.6.10");
        assert_eq!(validate_host("nas.local").unwrap(), "nas.local");
        assert!(validate_host("bad host").is_err());
        assert!(validate_host("a/b").is_err());
        assert!(validate_host("-oops").is_err());
        assert_eq!(validate_protocol("SMB").unwrap(), "smb");
        assert_eq!(validate_protocol("nfs4").unwrap(), "nfs");
        assert!(validate_protocol("ftp").is_err());
    }

    #[test]
    fn remote_path_rules() {
        assert_eq!(validate_remote_path("smb", "nas_data").unwrap(), "nas_data");
        assert!(validate_remote_path("smb", "a/b").is_err());
        assert_eq!(
            validate_remote_path("nfs", "/nas_data/图片").unwrap(),
            "/nas_data/图片"
        );
        assert!(validate_remote_path("nfs", "nas_data").is_err());
        assert!(validate_remote_path("nfs", "/a\nb").is_err());
    }

    #[test]
    fn stored_mount_keeps_password_on_update() {
        let mut input = base_input();
        input.password = None;
        let existing = build_stored(&base_input(), "nas", None).unwrap();
        let updated = build_stored(&input, "nas", Some(&existing)).unwrap();
        assert_eq!(updated.password, "secret");
        assert_eq!(updated.username, "user");
    }

    #[test]
    fn nfs_drops_credentials_and_guest_needs_no_password() {
        let mut input = base_input();
        input.protocol = "nfs".into();
        input.remote_path = "/nas_data".into();
        let stored = build_stored(&input, "nfs1", None).unwrap();
        assert_eq!(stored.protocol, "nfs");
        assert!(stored.username.is_empty());
        assert!(stored.password.is_empty());

        let mut guest = base_input();
        guest.username = None;
        guest.password = Some(String::new());
        let stored = build_stored(&guest, "g", None).unwrap();
        assert!(stored.username.is_empty());

        let mut bad = base_input();
        bad.username = Some(String::new());
        assert!(build_stored(&bad, "g", None).is_err());
    }

    #[test]
    fn mountinfo_path_unescape() {
        assert_eq!(decode_mount_path("/mnt/a\\040b"), "/mnt/a b");
    }
}
