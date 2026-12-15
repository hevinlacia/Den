//! 影视库：库目录扫描（v0 只做目录发现，元数据刮削为后续版本）
use axum::{Json, extract::State};
use serde::Serialize;
use std::collections::VecDeque;

use crate::{AppState, files::FileError};

const VIDEO_EXTS: &[&str] = &[
    "mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v", "ts", "rmvb", "rm", "mpg", "mpeg", "3gp",
];
const SCAN_MAX_ENTRIES: usize = 50_000;
const SCAN_MAX_RESULTS: usize = 500;
const SCAN_MAX_DEPTH: usize = 4;

#[derive(Serialize)]
pub struct Movie {
    /// 相对数据目录的路径（raw 播放直接用）
    pub path: String,
    /// 相对库根目录的目录（UI 分组展示），库根下为 ""
    pub parent: String,
    pub name: String,
    pub size: u64,
    pub modified: i64,
}

#[derive(Serialize)]
pub struct MoviesResponse {
    /// 库根目录（相对数据目录，如 "影视"）
    pub root: String,
    /// 扫描是否因上限截断
    pub truncated: bool,
    pub movies: Vec<Movie>,
}

fn is_video(name: &str) -> bool {
    name.rsplit('.')
        .next()
        .map(|ext| {
            let ext = ext.to_lowercase();
            // 名称不含点时 rsplit 返回自身，需排除（无扩展名视为非视频）
            ext != name.to_lowercase() && VIDEO_EXTS.contains(&ext.as_str())
        })
        .unwrap_or(false)
}

/// GET /api/movies 扫描库目录（DEN_MOVIES_DIR，默认 "影视"）下的视频文件。
/// BFS 层序（浅层优先），跳过隐藏文件，不跟随符号链接；库目录不存在返回空列表。
pub async fn list(State(s): State<AppState>) -> Result<Json<MoviesResponse>, FileError> {
    let root = s.movies_dir.clone();
    let data_canon = s
        .data_dir
        .canonicalize()
        .map_err(|_| FileError::NotFound)?;
    let lib_canon = data_canon.join(&s.movies_dir).canonicalize().unwrap_or_else(|_| {
        // canonicalize 失败（库目录不存在）→ 返回空列表而非报错
        data_canon.clone()
    });
    if lib_canon == data_canon && !s.data_dir.join(&s.movies_dir).exists() {
        return Ok(Json(MoviesResponse { root, truncated: false, movies: Vec::new() }));
    }
    if !lib_canon.starts_with(&data_canon) {
        return Err(FileError::Forbidden);
    }

    let data_root = data_canon.clone();
    let lib_root = lib_canon.clone();
    let (movies, truncated) = tokio::task::spawn_blocking(move || {
        let mut movies = Vec::new();
        let mut truncated = false;
        let mut scanned = 0usize;
        let mut queue = VecDeque::new();
        queue.push_back((lib_root.clone(), 0usize));
        'outer: while let Some((dir, depth)) = queue.pop_front() {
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
                        queue.push_back((entry.path(), depth + 1));
                    }
                    continue;
                }
                if !is_video(&name) {
                    continue;
                }
                let path = entry
                    .path()
                    .strip_prefix(&data_root)
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let parent = entry
                    .path()
                    .parent()
                    .and_then(|p| p.strip_prefix(&lib_root).ok())
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let (size, modified) = match entry.metadata() {
                    Ok(m) => (
                        m.len(),
                        m.modified()
                            .ok()
                            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                            .map(|d| d.as_secs() as i64)
                            .unwrap_or(0),
                    ),
                    Err(_) => (0, 0),
                };
                movies.push(Movie { path, parent, name, size, modified });
                if movies.len() >= SCAN_MAX_RESULTS {
                    truncated = true;
                    break 'outer;
                }
            }
        }
        movies.sort_by(|a, b| a.parent.cmp(&b.parent).then_with(|| a.name.cmp(&b.name)));
        (movies, truncated)
    })
    .await
    .map_err(|e| FileError::Io(std::io::Error::other(e)))?;

    Ok(Json(MoviesResponse { root, truncated, movies }))
}
