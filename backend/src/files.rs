use axum::{
    Json,
    extract::{Query, State, multipart::MultipartError},
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

use crate::AppState;

#[derive(Debug)]
pub enum FileError {
    NotFound,
    Forbidden,
    NotADirectory,
    /// 请求本身非法（multipart 解析失败、参数缺失等）
    BadRequest(String),
    /// 文件名非法（空、含路径分隔符、`..`、以 `.` 开头等）
    InvalidName,
    /// 目标已存在（mkdir/rename 冲突）
    AlreadyExists,
    Io(std::io::Error),
}

impl IntoResponse for FileError {
    fn into_response(self) -> Response {
        let (status, message): (StatusCode, String) = match self {
            FileError::NotFound => (StatusCode::NOT_FOUND, "路径不存在".into()),
            FileError::Forbidden => (StatusCode::FORBIDDEN, "非法路径".into()),
            FileError::NotADirectory => (StatusCode::BAD_REQUEST, "不是目录".into()),
            FileError::BadRequest(msg) => (StatusCode::BAD_REQUEST, msg),
            FileError::InvalidName => (StatusCode::BAD_REQUEST, "非法文件名".into()),
            FileError::AlreadyExists => (StatusCode::CONFLICT, "同名条目已存在".into()),
            FileError::Io(e) => {
                tracing::error!("文件 IO 错误: {e}");
                (StatusCode::INTERNAL_SERVER_ERROR, "读取失败".into())
            }
        };
        (status, Json(serde_json::json!({ "error": message }))).into_response()
    }
}

impl From<MultipartError> for FileError {
    fn from(e: MultipartError) -> Self {
        FileError::BadRequest(format!("上传数据无效: {e}"))
    }
}

/// 校验单段文件/目录名：拒绝空名、超长、路径分隔符、`..`、以 `.` 开头（隐藏文件不可见，避免误创建）。
fn validate_name(name: &str) -> Result<(), FileError> {
    let valid = !name.is_empty()
        && name.len() <= 255
        && !name.starts_with('.')
        && !name.contains(['/', '\\', '\0'])
        && name != "."
        && name != "..";
    if valid { Ok(()) } else { Err(FileError::InvalidName) }
}

/// 把相对路径解析到数据目录内的真实路径。
/// 安全：拒绝绝对路径与含 `..` 的分段，canonicalize 后校验仍在根目录内（防符号链接逃逸）。
pub(crate) fn resolve(root: &Path, rel: &str) -> Result<PathBuf, FileError> {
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

/// GET /api/files/raw?path=…（inline，预览/播放用；支持 Range 请求）
pub async fn raw(
    Query(q): Query<PathQuery>,
    State(s): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, FileError> {
    stream_file(&s.data_dir, &q.path, false, headers.get(header::RANGE)).await
}

/// GET /api/files/download?path=…（attachment 下载）
pub async fn download(
    Query(q): Query<PathQuery>,
    State(s): State<AppState>,
) -> Result<Response, FileError> {
    stream_file(&s.data_dir, &q.path, true, None).await
}

/// Range 解析结果
type ByteRange = (u64, u64);

/// 解析单段 `bytes=start-end` / `bytes=start-` / `bytes=-suffix`。
/// 返回：Some(Some(range)) = 可满足；Some(None) = 语法合法但越界（应 416）；None = 语法非法（应忽略，回 200 全量）。
fn parse_byte_range(spec: &str, total: u64) -> Option<Option<ByteRange>> {
    let spec = spec.trim();
    let body = spec.strip_prefix("bytes=")?;
    if body.contains(',') {
        return None; // 多段范围不支持，当作非法忽略
    }
    let (first, last) = body.split_once('-')?;
    let (first, last) = (first.trim(), last.trim());
    if first.is_empty() {
        // 后缀范围：bytes=-N → 最后 N 字节
        let n: u64 = last.parse().ok()?;
        if n == 0 || total == 0 {
            return Some(None);
        }
        Some(Some((total.saturating_sub(n), total - 1)))
    } else {
        let start: u64 = first.parse().ok()?;
        if start >= total {
            return Some(None); // 越界（先于 last<first 判断，RFC 9110 unsatisfiable）
        }
        let end = if last.is_empty() {
            total - 1
        } else {
            last.parse::<u64>().ok()?.min(total - 1)
        };
        if start > end {
            return None; // last < first：语法非法，忽略回 200
        }
        Some(Some((start, end)))
    }
}

/// 读文件并流式回传：attachment=下载响应；inline 支持单段 Range（相册缩略图回退原图也复用）
pub(crate) async fn stream_file(
    root: &Path,
    rel: &str,
    attachment: bool,
    range: Option<&HeaderValue>,
) -> Result<Response, FileError> {
    let path = resolve(root, rel)?;
    let meta = tokio::fs::metadata(&path).await.map_err(FileError::Io)?;
    if meta.is_dir() {
        return Err(FileError::NotADirectory);
    }
    let file = tokio::fs::File::open(&path).await.map_err(FileError::Io)?;
    let mime = mime_guess::from_path(&path).first_or_octet_stream();
    let total = meta.len();

    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "file".into());
    let mut builder = axum::http::Response::builder()
        .header(header::CONTENT_TYPE, mime.as_ref())
        .header(header::ACCEPT_RANGES, "bytes");
    if attachment {
        builder = builder.header(header::CONTENT_DISPOSITION, disposition(&name));
    }

    // Range 仅对 inline 生效（下载始终全量）
    if !attachment
        && let Some(spec) = range.and_then(|v| v.to_str().ok())
    {
            match parse_byte_range(spec, total) {
                Some(Some((start, end))) => {
                    use tokio::io::AsyncSeekExt as _;
                    let mut file = file;
                    file.seek(std::io::SeekFrom::Start(start))
                        .await
                        .map_err(FileError::Io)?;
                    let len = end - start + 1;
                    let body = axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(
                        file.take(len),
                    ));
                    return builder
                        .status(StatusCode::PARTIAL_CONTENT)
                        .header(header::CONTENT_RANGE, format!("bytes {start}-{end}/{total}"))
                        .header(header::CONTENT_LENGTH, len)
                        .body(body)
                        .map_err(|e| FileError::Io(std::io::Error::other(e)));
                }
                Some(None) => {
                    // 越界：416 + Content-Range: bytes */total
                    return builder
                        .status(StatusCode::RANGE_NOT_SATISFIABLE)
                        .header(header::CONTENT_RANGE, format!("bytes */{total}"))
                        .header(header::CONTENT_LENGTH, 0)
                        .body(axum::body::Body::empty())
                        .map_err(|e| FileError::Io(std::io::Error::other(e)));
                }
                None => {} // 语法非法：按 RFC 忽略，回全量 200
            }
    }

    builder
        .header(header::CONTENT_LENGTH, total)
        .body(axum::body::Body::from_stream(tokio_util::io::ReaderStream::new(
            file,
        )))
        .map_err(|e| FileError::Io(std::io::Error::other(e)))
}

// ---- 写操作与搜索 ----

#[derive(Deserialize)]
pub struct UploadQuery {
    /// 上传目标目录（相对数据目录）
    path: String,
}

#[derive(Serialize)]
pub struct UploadResponse {
    saved: usize,
}

/// POST /api/files/upload?path=目标目录（multipart，文件字段名固定为 `files`，可多个）
/// 同名文件直接覆盖（File::create 截断）。
pub async fn upload(
    Query(q): Query<UploadQuery>,
    State(s): State<AppState>,
    mut mp: axum::extract::Multipart,
) -> Result<Json<UploadResponse>, FileError> {
    let dir = resolve(&s.data_dir, &q.path)?;
    let meta = tokio::fs::metadata(&dir).await.map_err(FileError::Io)?;
    if !meta.is_dir() {
        return Err(FileError::NotADirectory);
    }

    let mut saved = 0usize;
    while let Some(mut field) = mp.next_field().await? {
        if field.name() != Some("files") {
            continue;
        }
        let Some(raw_name) = field.file_name() else {
            continue;
        };
        // 只取最后一段（浏览器可能带完整客户端路径），再走统一名称校验
        let name = raw_name.rsplit(['/', '\\']).next().unwrap_or("");
        validate_name(name)?;
        tracing::debug!("上传 {} → {}", name, dir.display());

        let dest = dir.join(name);
        let mut file = tokio::fs::File::create(&dest).await.map_err(FileError::Io)?;
        while let Some(chunk) = field.chunk().await? {
            file.write_all(&chunk).await.map_err(FileError::Io)?;
        }
        file.flush().await.map_err(FileError::Io)?;
        saved += 1;
    }

    if saved == 0 {
        return Err(FileError::BadRequest("未收到任何文件字段".into()));
    }
    Ok(Json(UploadResponse { saved }))
}

/// 响应结束后删除临时文件的 guard（挂在 body 流尾部）。
struct DeleteOnDrop(PathBuf);

impl Drop for DeleteOnDrop {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

/// GET /api/files/zip?path=相对目录 → 在线打包 zip 下载。
/// 实现方式：spawn_blocking 同步压缩到临时文件（含子目录，跳过隐藏文件），
/// 再流式回传；临时文件挂在响应流尾部，发送完自动删除。
pub async fn zip_dir(
    Query(q): Query<PathQuery>,
    State(s): State<AppState>,
) -> Result<Response, FileError> {
    let path = resolve(&s.data_dir, &q.path)?;
    let meta = tokio::fs::metadata(&path).await.map_err(FileError::Io)?;
    if !meta.is_dir() {
        return Err(FileError::NotADirectory);
    }
    let archive_name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "archive".into());

    let tmp = tempfile::Builder::new()
        .prefix("den-zip-")
        .suffix(".zip")
        .tempfile()
        .map_err(FileError::Io)?;
    let tmp_path = tmp.path().to_path_buf();
    // NamedTempFile drop 时会删文件，先持久化到磁盘路径再重建句柄
    drop(tmp);

    let root = path.clone();
    let prefix = archive_name.clone();
    let zip_target = tmp_path.clone();
    tokio::task::spawn_blocking(move || -> Result<(), FileError> {
        let file = std::fs::File::create(&zip_target).map_err(FileError::Io)?;
        let mut zw = zip::ZipWriter::new(file);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        for entry in walkdir::WalkDir::new(&root)
            .min_depth(1)
            .follow_links(false)
            .into_iter()
            .filter_entry(|e| {
                // 跳过隐藏文件/目录（与列表行为一致，也避开 .Trash-1000）
                e.file_name()
                    .to_str()
                    .map(|n| !n.starts_with('.'))
                    .unwrap_or(false)
            })
        {
            let entry = entry.map_err(|e| FileError::Io(std::io::Error::other(e)))?;
            let rel = entry
                .path()
                .strip_prefix(&root)
                .map_err(|e| FileError::Io(std::io::Error::other(e)))?;
            let arc_name = format!("{prefix}/{}", rel.to_string_lossy().replace('\\', "/"));
            if entry.file_type().is_dir() {
                zw.add_directory(&arc_name, options)
                    .map_err(|e| FileError::Io(std::io::Error::other(e)))?;
            } else {
                zw.start_file(&arc_name, options)
                    .map_err(|e| FileError::Io(std::io::Error::other(e)))?;
                let mut src = std::fs::File::open(entry.path()).map_err(FileError::Io)?;
                std::io::copy(&mut src, &mut zw).map_err(|e| FileError::Io(std::io::Error::other(e)))?;
            }
        }
        zw.finish().map_err(|e| FileError::Io(std::io::Error::other(e)))?;
        Ok(())
    })
    .await
    .map_err(|e| FileError::Io(std::io::Error::other(e)))??;

    let zip_meta = tokio::fs::metadata(&tmp_path).await.map_err(FileError::Io)?;
    let file = tokio::fs::File::open(&tmp_path).await.map_err(FileError::Io)?;
    let guard = DeleteOnDrop(tmp_path);

    let body = tokio_util::io::ReaderStream::new(file)
        .chain(futures_util::stream::once(async move {
            // 流末尾丢弃 guard 删除临时文件；空 chunk 对定长 body 无影响
            drop(guard);
            Ok::<_, std::io::Error>(axum::body::Bytes::new())
        }));

    axum::http::Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CONTENT_LENGTH, zip_meta.len())
        .header(header::CONTENT_DISPOSITION, disposition(&format!("{archive_name}.zip")))
        .body(axum::body::Body::from_stream(body))
        .map_err(|e| FileError::Io(std::io::Error::other(e)))
}

#[derive(Deserialize)]
pub struct SearchQuery {
    /// 搜索起点目录（可省略，默认根目录）
    path: Option<String>,
    /// 按文件名包含匹配（大小写不敏感）
    q: String,
    /// 结果类型过滤："dir" | "file"（缺省 = 全部）
    kind: Option<String>,
}

#[derive(Serialize)]
pub struct SearchHit {
    /// 命中项所在目录（相对搜索起点的路径，根为 ""）
    pub parent: String,
    pub name: String,
    /// "dir" | "file"
    pub kind: &'static str,
    pub size: u64,
    pub modified: i64,
}

#[derive(Serialize)]
pub struct SearchResponse {
    /// 搜索起点（相对数据目录）
    pub path: String,
    pub query: String,
    /// 本次生效的类型过滤（"all" | "dir" | "file"）
    pub kind: &'static str,
    /// 结果是否因达到上限而被截断
    pub truncated: bool,
    /// 实际扫描的条目数（含不匹配的）
    pub scanned: usize,
    pub results: Vec<SearchHit>,
}

const SEARCH_MAX_RESULTS: usize = 200;
const SEARCH_MAX_SCAN: usize = 200_000;
const SEARCH_MAX_DEPTH: usize = 32;

/// GET /api/files/search?path=&q=&kind= 递归搜索子树内文件名（跳过隐藏文件）。
/// 实现：BFS 层序遍历——浅层命中优先返回，不被深层大目录淹没；
/// readdir 的 file_type 对 symlink 返回 false，不会跟随符号链接（防逃逸）。
pub async fn search(
    Query(q): Query<SearchQuery>,
    State(s): State<AppState>,
) -> Result<Json<SearchResponse>, FileError> {
    let query = q.q.trim().to_string();
    if query.is_empty() {
        return Err(FileError::BadRequest("搜索词不能为空".into()));
    }
    let kind = match q.kind.as_deref() {
        None | Some("all") => "all",
        Some("dir") => "dir",
        Some("file") => "file",
        Some(other) => return Err(FileError::BadRequest(format!("非法 kind 过滤值: {other}"))),
    };
    let rel = q.path.unwrap_or_default();
    let dir = resolve(&s.data_dir, &rel)?;
    let needle = query.to_lowercase();

    let root = dir.clone();
    let (hits, truncated, scanned) = tokio::task::spawn_blocking(move || {
        let mut hits = Vec::new();
        let mut truncated = false;
        let mut scanned = 0usize;
        // BFS：队列存 (目录, 深度)，逐层扫描，保证浅层优先
        let mut queue = std::collections::VecDeque::new();
        queue.push_back((root.clone(), 0usize));
        'outer: while let Some((dir, depth)) = queue.pop_front() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                scanned += 1;
                if scanned > SEARCH_MAX_SCAN {
                    truncated = true;
                    break 'outer;
                }
                let name = entry.file_name().to_string_lossy().into_owned();
                if name.starts_with('.') {
                    continue;
                }
                let Ok(ft) = entry.file_type() else {
                    continue;
                };
                let is_dir = ft.is_dir();
                let kind_match = kind == "all"
                    || (kind == "dir" && is_dir)
                    || (kind == "file" && !is_dir);
                if kind_match && name.to_lowercase().contains(&needle) {
                    let parent = entry
                        .path()
                        .parent()
                        .and_then(|p| p.strip_prefix(&root).ok())
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    let (size, modified) = if is_dir {
                        (0, 0)
                    } else {
                        match entry.metadata() {
                            Ok(m) => (
                                m.len(),
                                m.modified()
                                    .ok()
                                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                                    .map(|d| d.as_secs() as i64)
                                    .unwrap_or(0),
                            ),
                            Err(_) => (0, 0),
                        }
                    };
                    hits.push(SearchHit {
                        parent,
                        name,
                        kind: if is_dir { "dir" } else { "file" },
                        size,
                        modified,
                    });
                    if hits.len() >= SEARCH_MAX_RESULTS {
                        truncated = true;
                        break 'outer;
                    }
                }
                if is_dir && depth + 1 < SEARCH_MAX_DEPTH {
                    queue.push_back((entry.path(), depth + 1));
                }
            }
        }
        (hits, truncated, scanned)
    })
    .await
    .map_err(|e| FileError::Io(std::io::Error::other(e)))?;

    Ok(Json(SearchResponse { path: rel, query, kind, truncated, scanned, results: hits }))
}

#[derive(Deserialize)]
pub struct DirOpBody {
    /// 目标父目录（相对数据目录）
    path: String,
    /// 单段名称（新建/待操作条目）
    name: String,
}

/// POST /api/files/mkdir { path, name } → 201
pub async fn mkdir(
    State(s): State<AppState>,
    Json(b): Json<DirOpBody>,
) -> Result<StatusCode, FileError> {
    validate_name(&b.name)?;
    let dir = resolve(&s.data_dir, &b.path)?;
    let target = dir.join(&b.name);
    tokio::fs::create_dir(&target).await.map_err(|e| {
        if e.kind() == std::io::ErrorKind::AlreadyExists {
            FileError::AlreadyExists
        } else {
            FileError::Io(e)
        }
    })?;
    Ok(StatusCode::CREATED)
}

#[derive(Deserialize)]
pub struct RenameBody {
    path: String,
    name: String,
    new_name: String,
}

/// POST /api/files/rename { path, name, new_name }（同目录内重命名）
pub async fn rename(
    State(s): State<AppState>,
    Json(b): Json<RenameBody>,
) -> Result<StatusCode, FileError> {
    validate_name(&b.name)?;
    validate_name(&b.new_name)?;
    let dir = resolve(&s.data_dir, &b.path)?;
    let from = dir.join(&b.name);
    let to = dir.join(&b.new_name);
    if tokio::fs::symlink_metadata(&to).await.is_ok() {
        return Err(FileError::AlreadyExists);
    }
    tokio::fs::rename(&from, &to)
        .await
        .map_err(|e| if e.kind() == std::io::ErrorKind::NotFound { FileError::NotFound } else { FileError::Io(e) })?;
    Ok(StatusCode::NO_CONTENT)
}

/// POST /api/files/delete { path, name }（文件或目录递归删除，204）
pub async fn delete(
    State(s): State<AppState>,
    Json(b): Json<DirOpBody>,
) -> Result<StatusCode, FileError> {
    validate_name(&b.name)?;
    let dir = resolve(&s.data_dir, &b.path)?;
    let target = dir.join(&b.name);
    // symlink_metadata：符号链接只删链接本身，不解引用（防越权删除）
    let meta = tokio::fs::symlink_metadata(&target)
        .await
        .map_err(|_| FileError::NotFound)?;
    if meta.is_dir() {
        tokio::fs::remove_dir_all(&target).await.map_err(FileError::Io)?;
    } else {
        tokio::fs::remove_file(&target).await.map_err(FileError::Io)?;
    }
    tracing::info!("已删除 {}", target.display());
    Ok(StatusCode::NO_CONTENT)
}
