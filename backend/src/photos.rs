//! 相册：递归照片扫描 + 缩略图（磁盘缓存，解码失败回退原图）
use axum::{
    Json,
    extract::{Query, State},
    http::{StatusCode, header},
    response::{IntoResponse, Response},
};
use image::ImageDecoder as _;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};

use crate::{
    AppState,
    files::{self, FileError},
};

const SCAN_MAX_ENTRIES: usize = 200_000;
const SCAN_MAX_RESULTS: usize = 20_000;
const SCAN_MAX_DEPTH: usize = 16;

/// 缩略图默认边长与允许范围（px）
const THUMB_DEFAULT_SIZE: u32 = 400;
const THUMB_MIN_SIZE: u32 = 64;
const THUMB_MAX_SIZE: u32 = 1024;

/// 可被 image crate 解码生成缩略图的扩展名
const DECODABLE_EXTS: &[&str] = &["jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff"];
/// 照片扫描识别的扩展名（含服务端不解码、由浏览器自行显示的格式）
const PHOTO_EXTS: &[&str] = &[
    "jpg", "jpeg", "png", "gif", "webp", "bmp", "tif", "tiff", "heic", "heif", "avif",
];

#[derive(Deserialize)]
pub struct ListQuery {
    /// 扫描根目录（相对数据目录，缺省数据根）
    path: Option<String>,
}

#[derive(Serialize)]
pub struct Photo {
    /// 相对数据目录的完整路径（raw/thumb 直接用）
    pub path: String,
    /// 所在目录（相对扫描根，扫描根下为 ""），前端分组展示用
    pub dir: String,
    pub name: String,
    pub size: u64,
    pub modified: i64,
}

#[derive(Serialize)]
pub struct PhotosResponse {
    /// 扫描根目录（相对数据目录，数据根为 ""）
    pub root: String,
    /// 数据目录名（根分组展示用）
    pub root_name: String,
    /// 扫描是否因上限截断
    pub truncated: bool,
    pub photos: Vec<Photo>,
}

/// 取小写扩展名；无扩展名（rsplit 返回自身）返回 None
fn ext_of(name: &str) -> Option<String> {
    let lower = name.to_lowercase();
    let ext = lower.rsplit('.').next()?;
    if ext == lower {
        None
    } else {
        Some(ext.to_string())
    }
}

fn is_photo(name: &str) -> bool {
    ext_of(name).is_some_and(|e| PHOTO_EXTS.contains(&e.as_str()))
}

fn is_decodable(name: &str) -> bool {
    ext_of(name).is_some_and(|e| DECODABLE_EXTS.contains(&e.as_str()))
}

fn unix_secs(mtime: std::io::Result<std::time::SystemTime>) -> i64 {
    mtime
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// GET /api/photos?path= 递归扫描子树下的照片文件。
/// BFS 层序（浅层优先），跳过隐藏文件，不跟随符号链接；库不存在/为空返回空列表。
pub async fn list(
    Query(q): Query<ListQuery>,
    State(s): State<AppState>,
) -> Result<Json<PhotosResponse>, FileError> {
    let rel = q.path.unwrap_or_default();
    let root = files::resolve(&s.data_dir, &rel)?;
    let meta = tokio::fs::metadata(&root).await.map_err(FileError::Io)?;
    if !meta.is_dir() {
        return Err(FileError::NotADirectory);
    }
    let root_name = s
        .data_dir
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "data".into());

    let scan_root = root.clone();
    let scan_rel = rel.clone();
    let (photos, truncated) = tokio::task::spawn_blocking(move || {
        let mut photos = Vec::new();
        let mut truncated = false;
        let mut scanned = 0usize;
        let mut queue = VecDeque::new();
        queue.push_back((scan_root, scan_rel, 0usize));
        'outer: while let Some((dir, prefix, depth)) = queue.pop_front() {
            let Ok(rd) = std::fs::read_dir(&dir) else {
                continue;
            };
            for entry in rd.flatten() {
                scanned += 1;
                if scanned > SCAN_MAX_ENTRIES {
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
                if ft.is_dir() {
                    if depth + 1 < SCAN_MAX_DEPTH {
                        let child_prefix = if prefix.is_empty() {
                            name.clone()
                        } else {
                            format!("{prefix}/{name}")
                        };
                        queue.push_back((entry.path(), child_prefix, depth + 1));
                    }
                    continue;
                }
                if !ft.is_file() || !is_photo(&name) {
                    continue;
                }
                let path = if prefix.is_empty() {
                    name.clone()
                } else {
                    format!("{prefix}/{name}")
                };
                let (size, modified) = match entry.metadata() {
                    Ok(m) => (m.len(), unix_secs(m.modified())),
                    Err(_) => (0, 0),
                };
                photos.push(Photo {
                    path,
                    dir: prefix.clone(),
                    name,
                    size,
                    modified,
                });
                if photos.len() >= SCAN_MAX_RESULTS {
                    truncated = true;
                    break 'outer;
                }
            }
        }
        photos.sort_by(|a, b| a.dir.cmp(&b.dir).then_with(|| a.name.cmp(&b.name)));
        (photos, truncated)
    })
    .await
    .map_err(|e| FileError::Io(std::io::Error::other(e)))?;

    Ok(Json(PhotosResponse {
        root: rel,
        root_name,
        truncated,
        photos,
    }))
}

#[derive(Deserialize)]
pub struct ThumbQuery {
    path: String,
    /// 缩略图最长边（px），缺省 400，范围 64–1024
    size: Option<u32>,
}

/// GET /api/photos/thumb?path=&size= 生成（或命中缓存）JPEG 缩略图。
/// 解码失败或格式不支持时回退返回原图 bytes，由浏览器决定能否显示（如 Safari 的 heic）。
pub async fn thumb(
    Query(q): Query<ThumbQuery>,
    State(s): State<AppState>,
) -> Result<Response, FileError> {
    let size = q
        .size
        .unwrap_or(THUMB_DEFAULT_SIZE)
        .clamp(THUMB_MIN_SIZE, THUMB_MAX_SIZE);
    let src = files::resolve(&s.data_dir, &q.path)?;
    let meta = tokio::fs::metadata(&src).await.map_err(FileError::Io)?;
    if meta.is_dir() {
        return Err(FileError::NotADirectory);
    }
    if !is_decodable(&q.path) {
        return files::stream_file(&s.data_dir, &q.path, false, None).await;
    }

    // 缓存键含路径哈希 + mtime + size + 目标边长，原图变更自动失效
    let cache_file = thumb_cache_file(
        &s.cache_dir,
        &q.path,
        unix_secs(meta.modified()),
        meta.len(),
        size,
    );
    if let Ok(bytes) = tokio::fs::read(&cache_file).await {
        return Ok(jpeg_response(bytes));
    }

    // 解码是 CPU 密集操作，放阻塞线程池
    let gen_path = src.clone();
    let generated = tokio::task::spawn_blocking(move || generate_thumb(&gen_path, size)).await;
    match generated {
        Ok(Ok(bytes)) => {
            if let Some(parent) = cache_file.parent() {
                let _ = tokio::fs::create_dir_all(parent).await;
            }
            let _ = tokio::fs::write(&cache_file, &bytes).await;
            Ok(jpeg_response(bytes))
        }
        Ok(Err(e)) => {
            tracing::debug!("缩略图生成失败，回退原图 {}: {e}", q.path);
            files::stream_file(&s.data_dir, &q.path, false, None).await
        }
        Err(e) => Err(FileError::Io(std::io::Error::other(e))),
    }
}

/// FNV-1a 64：缓存文件名用（路径可能很长且含分隔符，不适合直接做文件名）
fn fnv1a(data: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in data {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn thumb_cache_file(cache_dir: &Path, rel: &str, mtime: i64, len: u64, size: u32) -> PathBuf {
    cache_dir.join(format!(
        "{:016x}-{mtime:x}-{len:x}-{size}.jpg",
        fnv1a(rel.as_bytes())
    ))
}

/// 解码 + EXIF 方向矫正 + 等比缩到框内 + 编码 JPEG
fn generate_thumb(
    path: &Path,
    size: u32,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    let mut decoder = image::ImageReader::open(path)?
        .with_guessed_format()?
        .into_decoder()?;
    let orientation = decoder
        .orientation()
        .unwrap_or(image::metadata::Orientation::NoTransforms);
    let mut img = image::DynamicImage::from_decoder(decoder)?;
    img.apply_orientation(orientation);
    let thumb = img.thumbnail(size, size);
    let mut buf = std::io::Cursor::new(Vec::new());
    thumb.write_to(&mut buf, image::ImageFormat::Jpeg)?;
    Ok(buf.into_inner())
}

fn jpeg_response(bytes: Vec<u8>) -> Response {
    axum::http::Response::builder()
        .header(header::CONTENT_TYPE, "image/jpeg")
        .header(header::CACHE_CONTROL, "public, max-age=86400")
        .header(header::CONTENT_LENGTH, bytes.len())
        .body(axum::body::Body::from(bytes))
        .unwrap_or_else(|_| StatusCode::INTERNAL_SERVER_ERROR.into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv1a_matches_known_vectors() {
        assert_eq!(fnv1a(b""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(fnv1a(b"a"), 0xaf63_dc4c_8601_ec8c);
        assert_eq!(
            fnv1a(b"foobar"),
            0x85944171f73967e8,
        );
    }

    #[test]
    fn photo_ext_detection() {
        assert!(is_photo("IMG_0001.JPG"));
        assert!(is_photo("a.b.webp"));
        assert!(is_photo("creenshot.avif"));
        assert!(!is_photo("noext"));
        assert!(!is_photo("movie.mp4"));
        assert!(!is_photo("readme.txt"));
    }

    #[test]
    fn decodable_ext_detection() {
        assert!(is_decodable("a.jpg"));
        assert!(is_decodable("a.TIFF"));
        assert!(!is_decodable("a.heic")); // 不解码，走回退
        assert!(!is_decodable("a.avif"));
    }

    #[test]
    fn cache_key_changes_with_mtime_and_size() {
        let a = thumb_cache_file(Path::new("/tmp"), "图片/a.jpg", 100, 10, 400);
        let b = thumb_cache_file(Path::new("/tmp"), "图片/a.jpg", 200, 10, 400);
        let c = thumb_cache_file(Path::new("/tmp"), "图片/b.jpg", 100, 10, 400);
        assert_ne!(a, b);
        assert_ne!(a, c);
        assert_eq!(a.extension().and_then(|e| e.to_str()), Some("jpg"));
    }

    #[test]
    fn thumbnail_converts_and_fits() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("in.png");
        image::DynamicImage::new_rgb8(800, 600)
            .save_with_format(&src, image::ImageFormat::Png)
            .unwrap();
        let bytes = generate_thumb(&src, 256).unwrap();
        let decoded = image::load_from_memory(&bytes).unwrap();
        // 等比缩到 256 框内：800x600 → 256x192
        assert_eq!((decoded.width(), decoded.height()), (256, 192));
    }
}
