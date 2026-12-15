mod files;
mod movies;
mod photos;
mod shares;

use axum::{Json, Router, extract::DefaultBodyLimit, routing::{get, post, put}};
use serde::Serialize;
use std::path::PathBuf;
use tower_http::cors::CorsLayer;
use tower_http::services::{ServeDir, ServeFile};
use tracing::{info, warn};

#[derive(Clone)]
pub struct AppState {
    /// 文件浏览根目录（DEN_DATA_DIR）
    pub data_dir: PathBuf,
    /// 影视库目录（相对 data_dir，DEN_MOVIES_DIR）
    pub movies_dir: String,
    /// 缩略图磁盘缓存目录（DEN_CACHE_DIR）
    pub cache_dir: PathBuf,
    /// 远程挂载根目录（相对 data_dir，DEN_MOUNTS_BASE，默认 网络挂载）
    pub mounts_base: String,
    /// Samba 托管共享配置（DEN_SMB_SHARES_CONF）
    pub smb_conf: PathBuf,
    /// nfs-ganesha 托管导出配置（DEN_NFS_EXPORTS_CONF）
    pub nfs_conf: PathBuf,
    /// 远程挂载配置（DEN_REMOTE_MOUNTS_FILE，含 SMB 密码，0600）
    pub remote_mounts_file: PathBuf,
}

#[derive(Serialize)]
struct Health {
    name: String,
    status: String,
    version: String,
}

async fn health() -> Json<Health> {
    Json(Health {
        name: "Den".into(),
        status: "ok".into(),
        version: env!("CARGO_PKG_VERSION").into(),
    })
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "den_server=debug,tower_http=info".into()),
        )
        .init();

    let data_dir =
        PathBuf::from(std::env::var("DEN_DATA_DIR").unwrap_or_else(|_| "/mnt/nas_data".into()));
    if !data_dir.is_dir() {
        warn!(
            "DEN_DATA_DIR 不存在或不是目录: {}（文件接口将返回 404）",
            data_dir.display()
        );
    }
    // 影视库目录（相对 data_dir），拒绝绝对路径与 .. 越界
    let mut movies_dir = std::env::var("DEN_MOVIES_DIR").unwrap_or_else(|_| "影视".into());
    if movies_dir.starts_with('/') || movies_dir.split('/').any(|seg| seg == "..") {
        warn!("DEN_MOVIES_DIR 非法（拒绝绝对路径/..）: {movies_dir}，回退默认 影视");
        movies_dir = "影视".into();
    }
    // 缩略图缓存目录：默认系统临时目录（数据目录保持只读契约，重启后按需重建）
    let cache_dir = std::env::var("DEN_CACHE_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| std::env::temp_dir().join("den").join("thumbs"));
    // 远程挂载根目录（相对 data_dir），拒绝绝对路径与 .. 越界
    let mut mounts_base = std::env::var("DEN_MOUNTS_BASE").unwrap_or_else(|_| "网络挂载".into());
    if mounts_base.starts_with('/') || mounts_base.split('/').any(|seg| seg == "..") {
        warn!("DEN_MOUNTS_BASE 非法（拒绝绝对路径/..）: {mounts_base}，回退默认 网络挂载");
        mounts_base = "网络挂载".into();
    }
    let smb_conf = PathBuf::from(
        std::env::var("DEN_SMB_SHARES_CONF").unwrap_or_else(|_| "/etc/samba/den-shares.conf".into()),
    );
    let nfs_conf = PathBuf::from(
        std::env::var("DEN_NFS_EXPORTS_CONF")
            .unwrap_or_else(|_| "/etc/ganesha/den-exports.conf".into()),
    );
    let remote_mounts_file = PathBuf::from(
        std::env::var("DEN_REMOTE_MOUNTS_FILE")
            .unwrap_or_else(|_| "/etc/den/remote-mounts.json".into()),
    );
    let state = AppState {
        data_dir,
        movies_dir,
        cache_dir,
        mounts_base,
        smb_conf,
        nfs_conf,
        remote_mounts_file,
    };

    // 启动时后台重挂远程共享（失败只记日志，不阻塞服务）
    let automount_state = state.clone();
    tokio::spawn(async move { shares::mounts::automount(automount_state).await });

    // 生产模式下托管前端构建产物（SPA fallback 到 index.html）
    // 部署机用 DEN_STATIC_DIR 指向 dist（构建机路径在部署机不存在）；缺省回退仓内相对路径
    let static_dir = std::env::var("DEN_STATIC_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../frontend/dist")
        });
    let serve_static = ServeDir::new(&static_dir)
        .not_found_service(ServeFile::new(static_dir.join("index.html")));

    let app = Router::new()
        .route("/api/health", get(health))
        .route("/api/files", get(files::list))
        .route("/api/files/raw", get(files::raw))
        .route("/api/files/download", get(files::download))
        .route("/api/files/upload", post(files::upload))
        .route("/api/files/zip", get(files::zip_dir))
        .route("/api/files/search", get(files::search))
        .route("/api/files/mkdir", post(files::mkdir))
        .route("/api/files/rename", post(files::rename))
        .route("/api/files/delete", post(files::delete))
        .route("/api/movies", get(movies::list))
        .route("/api/photos", get(photos::list))
        .route("/api/photos/thumb", get(photos::thumb))
        // 设置页：网络共享（SMB/NFS 服务端配置 + 远程挂载）
        .route(
            "/api/shares/smb",
            get(shares::smb::list).post(shares::smb::create),
        )
        .route(
            "/api/shares/smb/users",
            post(shares::smb::set_user),
        )
        .route(
            "/api/shares/smb/users/{username}",
            axum::routing::delete(shares::smb::delete_user),
        )
        .route(
            "/api/shares/smb/{name}",
            put(shares::smb::update).delete(shares::smb::delete),
        )
        .route(
            "/api/shares/nfs",
            get(shares::nfs::list).post(shares::nfs::create),
        )
        .route(
            "/api/shares/nfs/{name}",
            put(shares::nfs::update).delete(shares::nfs::delete),
        )
        .route(
            "/api/shares/mounts",
            get(shares::mounts::list).post(shares::mounts::create),
        )
        .route(
            "/api/shares/mounts/{name}",
            put(shares::mounts::update).delete(shares::mounts::delete),
        )
        .route(
            "/api/shares/mounts/{name}/mount",
            post(shares::mounts::mount_one),
        )
        .route(
            "/api/shares/mounts/{name}/unmount",
            post(shares::mounts::unmount_one),
        )
        // 上传体上限 2GB（NAS 大文件场景）
        .layer(DefaultBodyLimit::max(2 * 1024 * 1024 * 1024))
        .fallback_service(serve_static)
        .layer(CorsLayer::permissive())
        .with_state(state);

    let port: u16 = std::env::var("PORT")
        .ok()
        .and_then(|p| p.parse().ok())
        .unwrap_or(8000);
    let addr = std::net::SocketAddr::from(([0, 0, 0, 0], port));
    info!("Den server listening on http://{addr}");

    let listener = tokio::net::TcpListener::bind(addr)
        .await
        .expect("failed to bind port");
    axum::serve(listener, app)
        .with_graceful_shutdown(async {
            tokio::signal::ctrl_c().await.ok();
            info!("shutting down");
        })
        .await
        .expect("server error");
}
