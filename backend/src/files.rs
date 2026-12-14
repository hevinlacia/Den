use axum::{
    Json,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

use crate::AppState;

#[derive(Debug)]
pub enum FileError {
    NotFound,
    Forbidden,
    NotADirectory,
    Io(std::io::Error),
}

impl IntoResponse for FileError {
    fn into_response(self) -> Response {
        let (status, message) = match self {
            FileError::NotFound => (StatusCode::NOT_FOUND, "路径不存在"),
            FileError::Forbidden => (StatusCode::FORBIDDEN, "非法路径"),
            FileError::NotADirectory => (StatusCode::BAD_REQUEST, "不是目录"),
            FileError::Io(e) => {
                tracing::error!("文件 IO 错误: {e}");
                (StatusCode::INTERNAL_SERVER_ERROR, "读取失败")
            }
        };
        (status, Json(serde_json::json!({ "error": message }))).into_response()
    }
}

/// 把相对路径解析到数据目录内的真实路径。
/// 安全：拒绝绝对路径与含 `..` 的分段，canonicalize 后校验仍在根目录内（防符号链接逃逸）。
fn resolve(root: &Path, rel: &str) -> Result<PathBuf, FileError> {
    let root = root.canonicalize().map_err(|_| FileError::NotFound)?;
    let rel = rel.trim_start_matches('/');
    if Path::new(rel).is_absolute() || rel.split('/').any(|seg| seg == "..") {
        return Err(FileError::Forbidden);
    }
    if rel.is_empty() {
        return Ok(root);
    }
    let target = root.join(rel);
    let canon = target.canonicalize().map_err(|_| FileError::NotFound)?;
    if !canon.starts_with(&root) {
        return Err(FileError::Forbidden);
    }
    Ok(canon)
}

#[derive(Deserialize)]
pub struct ListQuery {
    path: Option<String>,
}

#[derive(Serialize)]
pub struct Entry {
    pub name: String,
    /// "dir" | "file"
    pub kind: &'static str,
    /// 字节数（目录为 0）
    pub size: u64,
    /// 修改时间，Unix 时间戳（秒）
    pub modified: i64,
}

#[derive(Serialize)]
pub struct ListResponse {
    /// 相对数据目录的路径，根目录为 ""
    pub path: String,
    /// 数据目录名（面包屑根节点展示用）
    pub root_name: String,
    pub entries: Vec<Entry>,
}

/// GET /api/files?path=相对路径（可省略，默认根目录）
pub async fn list(
    Query(q): Query<ListQuery>,
    State(s): State<AppState>,
) -> Result<Json<ListResponse>, FileError> {
    let rel = q.path.unwrap_or_default();
    let dir = resolve(&s.data_dir, &rel)?;
    let meta = tokio::fs::metadata(&dir).await.map_err(FileError::Io)?;
    if !meta.is_dir() {
        return Err(FileError::NotADirectory);
    }

    let mut rd = tokio::fs::read_dir(&dir).await.map_err(FileError::Io)?;
    let mut entries = Vec::new();
    while let Some(item) = rd.next_entry().await.map_err(FileError::Io)? {
        let name = item.file_name().to_string_lossy().into_owned();
        if name.starts_with('.') {
            continue; // 隐藏 dotfiles（如 .Trash-1000）
        }
        let Ok(m) = item.metadata().await else {
            continue;
        };
        entries.push(Entry {
            name,
            kind: if m.is_dir() { "dir" } else { "file" },
            size: m.len(),
            modified: m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0),
        });
    }
    // 目录在前，再按名称升序
    entries
        .sort_by(|a, b| a.kind.cmp(b.kind).then_with(|| a.name.cmp(&b.name)));

    Ok(Json(ListResponse {
        root_name: s
            .data_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "data".into()),
        path: rel,
        entries,
    }))
}

#[derive(Deserialize)]
pub struct PathQuery {
    path: String,
}

/// 下载响应的 Content-Disposition（RFC 5987：非 ASCII 文件名放 filename*）
fn disposition(name: &str) -> String {
    let encoded = percent_encoding::percent_encode(
        name.as_bytes(),
        percent_encoding::NON_ALPHANUMERIC,
    )
    .to_string();
    let ascii_fallback = if name.is_ascii() {
        name.to_string()
    } else {
        "file".to_string()
    };
    format!("attachment; filename=\"{ascii_fallback}\"; filename*=UTF-8''{encoded}")
}

/// GET /api/files/raw?path=…（inline，预览用）
pub async fn raw(Query(q): Query<PathQuery>, State(s): State<AppState>) -> Result<Response, FileError> {
    stream_file(&s.data_dir, &q.path, false).await
}

/// GET /api/files/download?path=…（attachment 下载）
pub async fn download(
    Query(q): Query<PathQuery>,
    State(s): State<AppState>,
) -> Result<Response, FileError> {
    stream_file(&s.data_dir, &q.path, true).await
}

async fn stream_file(root: &Path, rel: &str, attachment: bool) -> Result<Response, FileError> {
    let path = resolve(root, rel)?;
    let meta = tokio::fs::metadata(&path).await.map_err(FileError::Io)?;
    if meta.is_dir() {
        return Err(FileError::NotADirectory);
    }
    let file = tokio::fs::File::open(&path).await.map_err(FileError::Io)?;
    let mime = mime_guess::from_path(&path).first_or_octet_stream();

    let mut builder = axum::http::Response::builder()
        .header(header::CONTENT_TYPE, mime.as_ref())
        .header(header::CONTENT_LENGTH, meta.len());
    if attachment {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "file".into());
        builder = builder.header(header::CONTENT_DISPOSITION, disposition(&name));
    }

    let body = axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(file));
    builder.body(body).map_err(|e| FileError::Io(std::io::Error::other(e)))
}
