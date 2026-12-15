//! NFS 导出管理（nfs-ganesha 托管配置 /etc/ganesha/den-exports.conf）
use axum::{
    Json,
    extract::{Path as AxumPath, State},
    http::StatusCode,
};
use serde::{Deserialize, Serialize};
use std::net::{Ipv4Addr, Ipv6Addr};
use std::path::Path;

use super::{
    ShareError, data_root, rel_from_abs, resolve_share_dir, run_cmd, service_state,
    validate_slug, write_atomic, write_lock,
};
use crate::AppState;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct NfsExport {
    #[serde(default)]
    pub id: u32,
    /// 导出名，同时作为 NFSv4 pseudo 路径 `/<name>`
    pub name: String,
    /// 相对数据目录的路径，"" 表示数据根目录
    #[serde(default)]
    pub path: String,
    /// 允许访问的客户端，逗号分隔：`*` / IP / CIDR
    #[serde(default)]
    pub clients: String,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default = "default_true")]
    pub root_squash: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Deserialize)]
pub struct NfsExportInput {
    /// 新建时必填；更新时忽略（以 URL 中的名称为准）
    pub name: Option<String>,
    #[serde(default)]
    pub path: String,
    #[serde(default)]
    pub clients: String,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default = "default_true")]
    pub root_squash: bool,
}

#[derive(Serialize)]
pub struct NfsServices {
    pub nfs_ganesha: String,
    pub rpcbind: String,
}

#[derive(Serialize)]
pub struct NfsListResponse {
    pub services: NfsServices,
    pub exports: Vec<NfsExport>,
}

fn normalize_client(tok: &str) -> Result<String, ShareError> {
    if tok == "*" {
        return Ok("*".into());
    }
    if let Some((ip_part, prefix_part)) = tok.split_once('/') {
        let prefix: u8 = prefix_part
            .parse()
            .map_err(|_| ShareError::BadRequest(format!("非法客户端网段: {tok}")))?;
        if let Ok(v4) = ip_part.parse::<Ipv4Addr>() {
            if prefix > 32 {
                return Err(ShareError::BadRequest(format!("IPv4 前缀超出范围: {tok}")));
            }
            return Ok(format!("{v4}/{prefix}"));
        }
        if let Ok(v6) = ip_part.parse::<Ipv6Addr>() {
            if prefix > 128 {
                return Err(ShareError::BadRequest(format!("IPv6 前缀超出范围: {tok}")));
            }
            return Ok(format!("{v6}/{prefix}"));
        }
        return Err(ShareError::BadRequest(format!("非法客户端网段: {tok}")));
    }
    if let Ok(v4) = tok.parse::<Ipv4Addr>() {
        return Ok(v4.to_string());
    }
    if let Ok(v6) = tok.parse::<Ipv6Addr>() {
        return Ok(v6.to_string());
    }
    Err(ShareError::BadRequest(format!(
        "非法客户端地址: {tok}（支持 * / IPv4 / IPv6 / CIDR）"
    )))
}

fn normalize_clients(input: &str) -> Result<String, ShareError> {
    let mut list: Vec<String> = Vec::new();
    for raw in input.split([',', ' ', '\t', '\n', '\r']) {
        let tok = raw.trim();
        if tok.is_empty() {
            continue;
        }
        let norm = normalize_client(tok)?;
        if !list.iter().any(|x| x == &norm) {
            list.push(norm);
        }
    }
    if list.is_empty() {
        return Err(ShareError::BadRequest(
            "至少需要一个允许访问的客户端（如 192.168.6.0/24 或 *）".into(),
        ));
    }
    Ok(list.join(", "))
}

fn clients_tokens(clients: &str) -> Vec<String> {
    clients
        .split([',', ' ', '\t'])
        .map(str::trim)
        .filter(|x| !x.is_empty())
        .map(str::to_string)
        .collect()
}

fn escape_q(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

fn unescape_q(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == '\\' {
            if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn unquote(s: &str) -> String {
    let t = s.trim();
    if t.len() >= 2 && t.starts_with('"') && t.ends_with('"') {
        unescape_q(&t[1..t.len() - 1])
    } else {
        t.to_string()
    }
}

/// 生成 nfs-ganesha 托管导出配置
fn render_nfs_conf(exports: &[NfsExport], root: &Path) -> String {
    let mut out = String::from("# Den 管理的 NFS 导出（由 Den 设置页生成/维护，勿手工编辑）\n");
    for e in exports {
        let abs = if e.path.is_empty() {
            root.to_path_buf()
        } else {
            root.join(&e.path)
        };
        out.push_str("\nEXPORT {\n");
        out.push_str(&format!("    Export_Id = {};\n", e.id));
        out.push_str(&format!("    Path = \"{}\";\n", escape_q(&abs.to_string_lossy())));
        out.push_str(&format!("    Pseudo = \"/{}\";\n", e.name));
        out.push_str(&format!(
            "    Access_Type = {};\n",
            if e.read_only { "RO" } else { "RW" }
        ));
        out.push_str(&format!(
            "    Squash = {};\n",
            if e.root_squash {
                "Root_Squash"
            } else {
                "No_Root_Squash"
            }
        ));
        out.push_str("    Protocols = 3, 4;\n");
        out.push_str("    Transports = TCP;\n");
        out.push_str("    SecType = sys;\n");
        out.push_str("    FSAL {\n        Name = VFS;\n    }\n");
        out.push_str("    CLIENT {\n");
        for c in clients_tokens(&e.clients) {
            out.push_str(&format!("        Clients = {c};\n"));
        }
        out.push_str("    }\n");
        out.push_str("}\n");
    }
    out
}

fn parse_nfs_conf(content: &str, root: &Path) -> Result<Vec<NfsExport>, ShareError> {
    struct Raw {
        id: u32,
        path: Option<String>,
        pseudo: Option<String>,
        read_only: bool,
        root_squash: bool,
        clients: Vec<String>,
    }
    let mut exports = Vec::new();
    let mut cur: Option<Raw> = None;
    let mut in_fsal = false;
    let mut in_client = false;
    let mut depth = 0usize;

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if cur.is_none() {
            if line.starts_with("EXPORT") && line.contains('{') {
                cur = Some(Raw {
                    id: 0,
                    path: None,
                    pseudo: None,
                    read_only: false,
                    root_squash: true,
                    clients: Vec::new(),
                });
                depth = 1;
                in_fsal = false;
                in_client = false;
            }
            continue;
        }
        if in_fsal {
            if line.contains('}') {
                in_fsal = false;
                depth = depth.saturating_sub(1);
            }
            continue;
        }
        if in_client {
            if line == "}" || line == "};" {
                in_client = false;
                depth = depth.saturating_sub(1);
            } else if let Some((k, v)) = line.split_once('=')
                && k.trim().eq_ignore_ascii_case("Clients")
            {
                let val = v.trim().trim_end_matches(';').trim().trim_matches('"');
                for tok in val.split([',', ' ', '\t']) {
                    let t = tok.trim();
                    if !t.is_empty() && !cur.as_ref().unwrap().clients.iter().any(|x| x == t) {
                        cur.as_mut().unwrap().clients.push(t.to_string());
                    }
                }
            }
            continue;
        }
        if line.starts_with("CLIENT") && line.contains('{') {
            in_client = true;
            depth += 1;
            continue;
        }
        if line.starts_with("FSAL") && line.contains('{') {
            in_fsal = true;
            depth += 1;
            continue;
        }
        if line == "}" || line == "};" {
            depth -= 1;
            if depth == 0 {
                let raw = cur.take().unwrap();
                let path = raw
                    .path
                    .ok_or_else(|| ShareError::Internal("NFS 导出配置缺少 Path".into()))?;
                let pseudo = raw
                    .pseudo
                    .ok_or_else(|| ShareError::Internal("NFS 导出配置缺少 Pseudo".into()))?;
                let name = pseudo.trim_start_matches('/').to_string();
                if name.is_empty() {
                    return Err(ShareError::Internal("NFS 导出配置 Pseudo 为空".into()));
                }
                let rel = rel_from_abs(root, &path)?;
                exports.push(NfsExport {
                    id: raw.id,
                    name,
                    path: rel,
                    clients: raw.clients.join(", "),
                    read_only: raw.read_only,
                    root_squash: raw.root_squash,
                });
            }
            continue;
        }
        if let Some((k, v)) = line.split_once('=') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().trim_end_matches(';').trim().to_string();
            let raw = cur.as_mut().unwrap();
            match key.as_str() {
                "export_id" => raw.id = val.parse().unwrap_or(0),
                "path" => raw.path = Some(unquote(&val)),
                "pseudo" => raw.pseudo = Some(unquote(&val)),
                "access_type" => {
                    let up = val.to_ascii_uppercase();
                    raw.read_only = up == "RO" || up == "MDONLY_RO";
                }
                "squash" => {
                    let low = val.to_ascii_lowercase();
                    raw.root_squash = !low.contains("no_root_squash");
                }
                _ => {}
            }
        }
    }
    Ok(exports)
}

async fn load_nfs_exports(state: &AppState) -> Result<Vec<NfsExport>, ShareError> {
    let content = match tokio::fs::read_to_string(&state.nfs_conf).await {
        Ok(c) => c,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(ShareError::Internal(format!("读取 NFS 配置失败: {e}"))),
    };
    let root = data_root(state)?;
    parse_nfs_conf(&content, &root)
}

async fn write_nfs_exports(state: &AppState, exports: &[NfsExport]) -> Result<(), ShareError> {
    let root = data_root(state)?;
    let content = render_nfs_conf(exports, &root);
    let old = tokio::fs::read_to_string(&state.nfs_conf).await.ok();
    write_atomic(&state.nfs_conf, &content, 0o644).await?;

    let out = run_cmd("systemctl", &["reload", "nfs-ganesha"], None, &[], 15).await?;
    if out.ok {
        return Ok(());
    }
    // 服务未启动时尝试拉起
    let start = run_cmd("systemctl", &["start", "nfs-ganesha"], None, &[], 20).await?;
    if start.ok {
        return Ok(());
    }
    if let Some(old) = old {
        let _ = write_atomic(&state.nfs_conf, &old, 0o644).await;
    }
    Err(ShareError::Upstream(format!(
        "NFS 服务重载失败: {}",
        out.failure_message()
    )))
}

struct ValidatedNfs {
    path: String,
    clients: String,
    read_only: bool,
    root_squash: bool,
}

fn validate_nfs_input(state: &AppState, input: &NfsExportInput) -> Result<ValidatedNfs, ShareError> {
    let (path, _abs) = resolve_share_dir(state, &input.path)?;
    let clients = normalize_clients(&input.clients)?;
    Ok(ValidatedNfs {
        path,
        clients,
        read_only: input.read_only,
        root_squash: input.root_squash,
    })
}

/// GET /api/shares/nfs
pub async fn list(State(s): State<AppState>) -> Result<Json<NfsListResponse>, ShareError> {
    let exports = load_nfs_exports(&s).await?;
    let (nfs_ganesha, rpcbind) = tokio::join!(
        service_state("nfs-ganesha"),
        service_state("rpcbind")
    );
    Ok(Json(NfsListResponse {
        services: NfsServices {
            nfs_ganesha,
            rpcbind,
        },
        exports,
    }))
}

/// POST /api/shares/nfs
pub async fn create(
    State(s): State<AppState>,
    Json(input): Json<NfsExportInput>,
) -> Result<(StatusCode, Json<NfsExport>), ShareError> {
    let _guard = write_lock().lock().await;
    let name = input
        .name
        .as_deref()
        .map(str::trim)
        .ok_or_else(|| ShareError::BadRequest("缺少导出名".into()))?;
    validate_slug(name, "导出名")?;
    let v = validate_nfs_input(&s, &input)?;
    let mut exports = load_nfs_exports(&s).await?;
    if exports.iter().any(|e| e.name.eq_ignore_ascii_case(name)) {
        return Err(ShareError::Conflict(format!("导出名 {name} 已存在")));
    }
    let id = exports.iter().map(|e| e.id).max().unwrap_or(0) + 1;
    let exp = NfsExport {
        id,
        name: name.to_string(),
        path: v.path,
        clients: v.clients,
        read_only: v.read_only,
        root_squash: v.root_squash,
    };
    exports.push(exp.clone());
    write_nfs_exports(&s, &exports).await?;
    Ok((StatusCode::CREATED, Json(exp)))
}

/// PUT /api/shares/nfs/{name}
pub async fn update(
    State(s): State<AppState>,
    AxumPath(name): AxumPath<String>,
    Json(input): Json<NfsExportInput>,
) -> Result<Json<NfsExport>, ShareError> {
    let _guard = write_lock().lock().await;
    let mut exports = load_nfs_exports(&s).await?;
    let idx = exports
        .iter()
        .position(|e| e.name == name)
        .ok_or_else(|| ShareError::NotFound(format!("导出 {name} 不存在")))?;
    let v = validate_nfs_input(&s, &input)?;
    let updated = NfsExport {
        id: exports[idx].id,
        name: exports[idx].name.clone(),
        path: v.path,
        clients: v.clients,
        read_only: v.read_only,
        root_squash: v.root_squash,
    };
    exports[idx] = updated.clone();
    write_nfs_exports(&s, &exports).await?;
    Ok(Json(updated))
}

/// DELETE /api/shares/nfs/{name}
pub async fn delete(
    State(s): State<AppState>,
    AxumPath(name): AxumPath<String>,
) -> Result<StatusCode, ShareError> {
    let _guard = write_lock().lock().await;
    let mut exports = load_nfs_exports(&s).await?;
    let before = exports.len();
    exports.retain(|e| e.name != name);
    if exports.len() == before {
        return Err(ShareError::NotFound(format!("导出 {name} 不存在")));
    }
    write_nfs_exports(&s, &exports).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_and_parse_roundtrip() {
        let root = Path::new("/mnt/nas_data");
        let exports = vec![NfsExport {
            id: 1,
            name: "pics".into(),
            path: "图片/动漫".into(),
            clients: "192.168.6.0/24, *".into(),
            read_only: false,
            root_squash: true,
        }];
        let text = render_nfs_conf(&exports, root);
        assert!(text.contains("Pseudo = \"/pics\";"));
        assert!(text.contains("Path = \"/mnt/nas_data/图片/动漫\";"));
        assert!(text.contains("Clients = 192.168.6.0/24;"));
        assert!(text.contains("Clients = *;"));
        let parsed = parse_nfs_conf(&text, root).unwrap();
        assert_eq!(parsed, exports);
    }

    #[test]
    fn clients_validation() {
        assert_eq!(normalize_clients("192.168.6.0/24").unwrap(), "192.168.6.0/24");
        assert_eq!(
            normalize_clients("* , 10.0.0.0/8 10.0.0.0/8").unwrap(),
            "*, 10.0.0.0/8"
        );
        assert_eq!(normalize_clients("127.0.0.1").unwrap(), "127.0.0.1");
        assert_eq!(normalize_clients("fd00::/8").unwrap(), "fd00::/8");
        assert!(normalize_clients("").is_err());
        assert!(normalize_clients("192.168.6.0/33").is_err());
        assert!(normalize_clients("evil;rm").is_err());
    }

    #[test]
    fn parse_squash_and_ro_variants() {
        let root = Path::new("/data");
        let text = r#"
EXPORT {
    Export_Id = 7;
    Path = "/data/docs";
    Pseudo = "/docs";
    Access_Type = RO;
    Squash = No_Root_Squash;
    FSAL {
        Name = VFS;
    }
    CLIENT {
        Clients = 10.0.0.0/8;
        Clients = 192.168.0.0/16;
    }
}
"#;
        let parsed = parse_nfs_conf(text, root).unwrap();
        assert_eq!(parsed.len(), 1);
        let e = &parsed[0];
        assert_eq!(e.id, 7);
        assert_eq!(e.name, "docs");
        assert_eq!(e.path, "docs");
        assert!(e.read_only);
        assert!(!e.root_squash);
        assert_eq!(e.clients, "10.0.0.0/8, 192.168.0.0/16");
    }
}
