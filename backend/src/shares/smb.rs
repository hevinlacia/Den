//! SMB 共享与用户管理（Samba 托管配置 /etc/samba/den-shares.conf）
use axum::{
    Json,
    extract::{Path as AxumPath, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::path::Path;

use super::{
    ShareError, data_root, rel_from_abs, resolve_share_dir, run_cmd, service_state,
    validate_slug, write_atomic, write_lock,
};
use crate::AppState;

const RESERVED_SHARE_NAMES: &[&str] = &["global", "homes", "printers"];

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct SmbShare {
    pub name: String,
    /// 相对数据目录的路径，"" 表示数据根目录
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub guest_ok: bool,
    /// 允许访问的 SMB 用户名；空数组表示不限制（需要账号密码登录）
    #[serde(default)]
    pub valid_users: Vec<String>,
    #[serde(default)]
    pub comment: String,
}

#[derive(Deserialize)]
pub struct SmbShareInput {
    /// 新建时必填；更新时忽略（以 URL 中的名称为准）
    pub name: Option<String>,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub guest_ok: bool,
    #[serde(default)]
    pub valid_users: Vec<String>,
    #[serde(default)]
    pub comment: String,
}

#[derive(Deserialize)]
pub struct SmbUserInput {
    pub username: String,
    pub password: String,
}

#[derive(Serialize)]
pub struct SmbUser {
    pub name: String,
    /// 是否存在对应的本地 Unix 账号（/etc/passwd）
    pub unix: bool,
}

#[derive(Serialize)]
pub struct SmbServices {
    pub smbd: String,
    pub nmbd: String,
}

#[derive(Serialize)]
pub struct SmbListResponse {
    pub services: SmbServices,
    pub shares: Vec<SmbShare>,
    pub users: Vec<SmbUser>,
}

fn validate_share_name(name: &str) -> Result<(), ShareError> {
    validate_slug(name, "共享名")?;
    if RESERVED_SHARE_NAMES
        .iter()
        .any(|r| r.eq_ignore_ascii_case(name))
    {
        return Err(ShareError::BadRequest(format!("共享名 {name} 为 Samba 保留名")));
    }
    Ok(())
}

fn validate_username(name: &str) -> Result<(), ShareError> {
    let valid = !name.is_empty()
        && name.len() <= 32
        && (name.as_bytes()[0].is_ascii_lowercase() || name.as_bytes()[0] == b'_')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-');
    if !valid {
        return Err(ShareError::BadRequest(
            "非法用户名：需小写字母或下划线开头，仅允许小写字母/数字/_/-，且不超过 32 字符".into(),
        ));
    }
    Ok(())
}

fn validate_share_content(
    state: &AppState,
    input: &SmbShareInput,
) -> Result<SmbShareTemplate, ShareError> {
    let (path, _abs) = resolve_share_dir(state, &input.path)?;
    if input.comment.contains(['\n', '\r', '\0']) || input.comment.chars().count() > 200 {
        return Err(ShareError::BadRequest(
            "备注不能包含换行且不超过 200 字符".into(),
        ));
    }
    let mut valid_users = Vec::new();
    for raw in &input.valid_users {
        let u = raw.trim();
        if u.is_empty() {
            continue;
        }
        validate_username(u)?;
        if !valid_users.iter().any(|x: &String| x.eq_ignore_ascii_case(u)) {
            valid_users.push(u.to_string());
        }
    }
    Ok(SmbShareTemplate {
        path,
        read_only: input.read_only,
        guest_ok: input.guest_ok,
        valid_users,
        comment: input.comment.trim().to_string(),
    })
}

struct SmbShareTemplate {
    path: String,
    read_only: bool,
    guest_ok: bool,
    valid_users: Vec<String>,
    comment: String,
}

/// 生成 Samba 托管配置文件内容
fn render_smb_conf(shares: &[SmbShare], root: &Path) -> String {
    let mut out = String::from("# Den 管理的 Samba 共享（由 Den 设置页生成/维护，勿手工编辑）\n");
    for s in shares {
        let abs = if s.path.is_empty() {
            root.to_path_buf()
        } else {
            root.join(&s.path)
        };
        out.push_str(&format!("\n[{}]\n", s.name));
        out.push_str(&format!("   comment = {}\n", s.comment));
        out.push_str(&format!("   path = {}\n", abs.display()));
        out.push_str("   browseable = yes\n");
        out.push_str(&format!("   read only = {}\n", yes_no(s.read_only)));
        out.push_str(&format!("   guest ok = {}\n", yes_no(s.guest_ok)));
        if !s.valid_users.is_empty() {
            out.push_str(&format!("   valid users = {}\n", s.valid_users.join(", ")));
        }
        out.push_str("   force user = root\n");
        out.push_str("   force group = root\n");
        out.push_str("   create mask = 0664\n");
        out.push_str("   directory mask = 0775\n");
    }
    out
}

fn yes_no(v: bool) -> &'static str {
    if v { "yes" } else { "no" }
}

fn parse_bool(v: &str) -> Option<bool> {
    match v.trim().to_ascii_lowercase().as_str() {
        "yes" | "true" | "1" | "on" => Some(true),
        "no" | "false" | "0" | "off" => Some(false),
        _ => None,
    }
}

fn parse_smb_conf(content: &str, root: &Path) -> Result<Vec<SmbShare>, ShareError> {
    let mut shares: Vec<SmbShare> = Vec::new();
    let mut current: Option<(String, BTreeMap<String, String>)> = None;

    let finish = |cur: Option<(String, BTreeMap<String, String>)>,
                  shares: &mut Vec<SmbShare>|
     -> Result<(), ShareError> {
        let Some((name, kv)) = cur else {
            return Ok(());
        };
        if RESERVED_SHARE_NAMES
            .iter()
            .any(|r| r.eq_ignore_ascii_case(&name))
        {
            return Ok(());
        }
        let Some(path) = kv.get("path") else {
            return Err(ShareError::Internal(format!(
                "Samba 托管配置缺少 [{}] 的 path",
                name
            )));
        };
        let rel = rel_from_abs(root, path)?;
        let read_only = kv
            .get("read only")
            .and_then(|v| parse_bool(v))
            .or_else(|| kv.get("writable").and_then(|v| parse_bool(v)).map(|v| !v))
            .unwrap_or(true);
        let guest_ok = kv
            .get("guest ok")
            .and_then(|v| parse_bool(v))
            .or_else(|| kv.get("public").and_then(|v| parse_bool(v)))
            .unwrap_or(false);
        let valid_users = kv
            .get("valid users")
            .map(|v| {
                v.split([',', ' ', '\t'])
                    .map(str::trim)
                    .filter(|x| !x.is_empty())
                    .map(str::to_string)
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        let comment = kv.get("comment").cloned().unwrap_or_default();
        shares.push(SmbShare {
            name,
            path: rel,
            read_only,
            guest_ok,
            valid_users,
            comment,
        });
        Ok(())
    };

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') && line.len() >= 2 {
            finish(current.take(), &mut shares)?;
            let name = line[1..line.len() - 1].trim().to_string();
            current = Some((name, BTreeMap::new()));
            continue;
        }
        if let Some((_, kv)) = current.as_mut()
            && let Some((k, v)) = line.split_once('=')
        {
            kv.insert(k.trim().to_ascii_lowercase(), v.trim().to_string());
        }
    }
    finish(current.take(), &mut shares)?;
    Ok(shares)
}

async fn load_smb_shares(state: &AppState) -> Result<Vec<SmbShare>, ShareError> {
    let content = match tokio::fs::read_to_string(&state.smb_conf).await {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(ShareError::Internal(format!("读取 Samba 配置失败: {e}"))),
    };
    let root = data_root(state)?;
    parse_smb_conf(&content, &root)
}

async fn write_smb_shares(state: &AppState, shares: &[SmbShare]) -> Result<(), ShareError> {
    let root = data_root(state)?;
    let content = render_smb_conf(shares, &root);
    let old = tokio::fs::read_to_string(&state.smb_conf).await.ok();
    write_atomic(&state.smb_conf, &content, 0o644).await?;

    // testparm 校验（本机存在时强制校验，失败回滚）
    let conf_arg = state.smb_conf.to_string_lossy().to_string();
    match run_cmd("testparm", &["-s", &conf_arg], None, &[], 10).await {
        Ok(o) if !o.ok => {
            if let Some(old) = old {
                let _ = write_atomic(&state.smb_conf, &old, 0o644).await;
            }
            return Err(ShareError::BadRequest(format!(
                "Samba 配置校验失败: {}",
                o.failure_message()
            )));
        }
        Ok(_) => {}
        Err(ShareError::Internal(m)) => {
            tracing::warn!("跳过 testparm 校验（命令不可用）: {m}");
        }
        Err(e) => return Err(e),
    }

    let out = run_cmd("systemctl", &["reload", "smbd"], None, &[], 15).await?;
    if !out.ok {
        return Err(ShareError::Upstream(format!(
            "Samba 重载失败: {}",
            out.failure_message()
        )));
    }
    Ok(())
}

fn read_passwd() -> Result<BTreeMap<String, u32>, ShareError> {
    let content = std::fs::read_to_string("/etc/passwd")
        .map_err(|e| ShareError::Internal(format!("读取 /etc/passwd 失败: {e}")))?;
    let mut map = BTreeMap::new();
    for line in content.lines() {
        let mut parts = line.split(':');
        let Some(name) = parts.next() else { continue };
        let _pw = parts.next();
        let uid = parts.next().and_then(|u| u.parse::<u32>().ok());
        if let Some(uid) = uid {
            map.insert(name.to_string(), uid);
        }
    }
    Ok(map)
}

async fn smb_user_names() -> Result<Vec<String>, ShareError> {
    let out = match run_cmd("pdbedit", &["-L"], None, &[], 10).await {
        Ok(o) if o.ok => o,
        Ok(o) => {
            tracing::warn!("pdbedit -L 失败: {}", o.failure_message());
            return Ok(Vec::new());
        }
        Err(e) => {
            tracing::warn!("pdbedit 不可用: {e:?}");
            return Ok(Vec::new());
        }
    };
    let mut names: Vec<String> = out
        .stdout
        .lines()
        .filter_map(|l| l.split(':').next())
        .map(str::trim)
        .filter(|n| !n.is_empty())
        .map(str::to_string)
        .collect();
    names.sort();
    names.dedup();
    Ok(names)
}

async fn list_smb_users() -> Result<Vec<SmbUser>, ShareError> {
    let passwd = read_passwd()?;
    let mut names = smb_user_names().await?;
    names.sort();
    Ok(names
        .into_iter()
        .map(|name| {
            let unix = passwd.contains_key(&name);
            SmbUser { name, unix }
        })
        .collect())
}

/// GET /api/shares/smb
pub async fn list(State(s): State<AppState>) -> Result<Json<SmbListResponse>, ShareError> {
    let shares = load_smb_shares(&s).await?;
    let users = list_smb_users().await?;
    let (smbd, nmbd) = tokio::join!(service_state("smbd"), service_state("nmbd"));
    Ok(Json(SmbListResponse {
        services: SmbServices { smbd, nmbd },
        shares,
        users,
    }))
}

/// POST /api/shares/smb
pub async fn create(
    State(s): State<AppState>,
    Json(input): Json<SmbShareInput>,
) -> Result<(StatusCode, Json<SmbShare>), ShareError> {
    let _guard = write_lock().lock().await;
    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .ok_or_else(|| ShareError::BadRequest("缺少共享名".into()))?;
    validate_share_name(name)?;
    let tpl = validate_share_content(&s, &input)?;
    let mut shares = load_smb_shares(&s).await?;
    if shares
        .iter()
        .any(|x| x.name.eq_ignore_ascii_case(name))
    {
        return Err(ShareError::Conflict(format!("共享名 {name} 已存在")));
    }
    let share = SmbShare {
        name: name.to_string(),
        path: tpl.path,
        read_only: tpl.read_only,
        guest_ok: tpl.guest_ok,
        valid_users: tpl.valid_users,
        comment: tpl.comment,
    };
    shares.push(share.clone());
    write_smb_shares(&s, &shares).await?;
    Ok((StatusCode::CREATED, Json(share)))
}

/// PUT /api/shares/smb/{name}
pub async fn update(
    State(s): State<AppState>,
    AxumPath(name): AxumPath<String>,
    Json(input): Json<SmbShareInput>,
) -> Result<Json<SmbShare>, ShareError> {
    let _guard = write_lock().lock().await;
    let mut shares = load_smb_shares(&s).await?;
    let idx = shares
        .iter()
        .position(|x| x.name == name)
        .ok_or_else(|| ShareError::NotFound(format!("共享 {name} 不存在")))?;
    let tpl = validate_share_content(&s, &input)?;
    let updated = SmbShare {
        name: shares[idx].name.clone(),
        path: tpl.path,
        read_only: tpl.read_only,
        guest_ok: tpl.guest_ok,
        valid_users: tpl.valid_users,
        comment: tpl.comment,
    };
    shares[idx] = updated.clone();
    write_smb_shares(&s, &shares).await?;
    Ok(Json(updated))
}

/// DELETE /api/shares/smb/{name}
pub async fn delete(
    State(s): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Result<StatusCode, ShareError> {
    let _guard = write_lock().lock().await;
    let mut shares = load_smb_shares(&s).await?;
    let before = shares.len();
    shares.retain(|x| x.name != name);
    if shares.len() == before {
        return Err(ShareError::NotFound(format!("共享 {name} 不存在")));
    }
    write_smb_shares(&s, &shares).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /api/shares/smb/users —— 新增 SMB 用户或修改密码
pub async fn set_user(
    State(_s): State<AppState>,
    Json(input): Json<SmbUserInput>,
) -> Result<StatusCode, ShareError> {
    let _guard = write_lock().lock().await;
    let username = input.username.trim();
    validate_username(username)?;
    let password = input.password;
    if password.len() < 6 || password.len() > 128 || password.contains(['\n', '\r', '\0']) {
        return Err(ShareError::BadRequest(
            "密码长度需 6–128 字符，且不能包含换行".into(),
        ));
    }
    let passwd = read_passwd()?;
    if let Some(uid) = passwd.get(username) {
        if *uid < 1000 {
            return Err(ShareError::BadRequest(
                "系统账号（UID < 1000）不可用于 SMB".into(),
            ));
        }
    } else {
        let home = format!("/home/{username}");
        let out = run_cmd(
            "useradd",
            &["-M", "-d", &home, "-s", "/usr/sbin/nologin", username],
            None,
            &[],
            15,
        )
        .await?;
        if !out.ok {
            return Err(ShareError::Internal(format!(
                "创建系统用户失败: {}",
                out.failure_message()
            )));
        }
    }

    let existing = smb_user_names().await?;
    let is_existing = existing.iter().any(|n| n == username);
    let stdin_data = format!("{password}\n{password}\n");
    let mut args: Vec<&str> = vec!["-s"];
    if !is_existing {
        args.push("-a");
    }
    args.push(username);
    let out = run_cmd("smbpasswd", &args, Some(&stdin_data), &[], 15).await?;
    if !out.ok {
        return Err(ShareError::Internal(format!(
            "设置 SMB 密码失败: {}",
            out.failure_message()
        )));
    }
    let _ = run_cmd("smbpasswd", &["-e", username], None, &[], 10).await;
    Ok(StatusCode::NO_CONTENT)
}

/// DELETE /api/shares/smb/users/{username}
pub async fn delete_user(
    State(s): State<AppState>,
    AxumPath(username): AxumPath<String>,
) -> Result<StatusCode, ShareError> {
    let _guard = write_lock().lock().await;
    let username = username.trim();
    validate_username(username)?;
    let existing = smb_user_names().await?;
    if !existing.iter().any(|n| n == username) {
        return Err(ShareError::NotFound(format!("SMB 用户 {username} 不存在")));
    }
    let shares = load_smb_shares(&s).await?;
    let referenced: Vec<&str> = shares
        .iter()
        .filter(|sh| {
            sh.valid_users
                .iter()
                .any(|u| u.eq_ignore_ascii_case(username))
        })
        .map(|sh| sh.name.as_str())
        .collect();
    if !referenced.is_empty() {
        return Err(ShareError::Conflict(format!(
            "用户 {username} 仍被共享 {} 引用，请先修改共享的有效用户",
            referenced.join("、")
        )));
    }
    let out = run_cmd("pdbedit", &["-x", "-u", username], None, &[], 10).await?;
    if !out.ok {
        return Err(ShareError::Internal(format!(
            "删除 SMB 用户失败: {}",
            out.failure_message()
        )));
    }
    match run_cmd("userdel", &[username], None, &[], 15).await {
        Ok(o) if !o.ok => tracing::warn!("userdel {username} 失败（已删除 SMB 账号）: {}", o.failure_message()),
        Err(e) => tracing::warn!("userdel {username} 执行失败（已删除 SMB 账号）: {e:?}"),
        _ => {}
    }
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_and_parse_roundtrip() {
        let root = Path::new("/mnt/nas_data");
        let shares = vec![SmbShare {
            name: "nas_data".into(),
            path: String::new(),
            read_only: false,
            guest_ok: false,
            valid_users: vec!["nas".into()],
            comment: "主数据".into(),
        }];
        let text = render_smb_conf(&shares, root);
        assert!(text.contains("[nas_data]"));
        assert!(text.contains("path = /mnt/nas_data"));
        let parsed = parse_smb_conf(&text, root).unwrap();
        assert_eq!(parsed, shares);
    }

    #[test]
    fn parse_legacy_writable_and_public() {
        let root = Path::new("/data");
        let text = "[nas_data]\n path = /data/图片\n writable = yes\n public = yes\n valid users = nas, bob\n";
        let parsed = parse_smb_conf(text, root).unwrap();
        assert_eq!(parsed.len(), 1);
        let s = &parsed[0];
        assert_eq!(s.path, "图片");
        assert!(!s.read_only);
        assert!(s.guest_ok);
        assert_eq!(s.valid_users, vec!["nas", "bob"]);
    }

    #[test]
    fn reject_reserved_and_invalid_names() {
        assert!(validate_share_name("global").is_err());
        assert!(validate_share_name("Homes").is_err());
        assert!(validate_share_name("bad name").is_err());
        assert!(validate_share_name(".hidden").is_err());
        assert!(validate_share_name("nas_data-2").is_ok());
    }

    #[test]
    fn username_rules() {
        assert!(validate_username("nas").is_ok());
        assert!(validate_username("bob_2").is_ok());
        assert!(validate_username("root").is_ok()); // UID 校验在 set_user 中
        assert!(validate_username("Bob").is_err());
        assert!(validate_username("a b").is_err());
    }
}
