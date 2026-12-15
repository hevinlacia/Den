# Den 🏠

私人 NAS 的 Web 入口：文件、影视、照片的统一访问、播放与同步。

> Den = 窝。你的数据住在这里。

## 目录结构

```
Den/
├── backend/    # Rust + axum API 服务（默认端口 8000）
└── frontend/   # React + TypeScript + Vite（bun 管理依赖）
```

## 开发

后端：

```bash
cd backend
cargo run          # http://localhost:8000
```

前端（开发模式自带 /api 代理到 8000）：

```bash
cd frontend
bun install
bun dev            # http://localhost:5173
```

## 部署

统一走 ops-panel（目标机 192.168.6.211，服务名 den）：

```bash
scripts/deploy.sh              # 构建（前端 DEN_BASE_PATH=/den/）→ 打包 → ops-panel 部署 → edge 确认
scripts/deploy.sh --no-build   # 直接用现有产物打包
```

目标侧布局：`/opt/den/releases/<version>` + `current` symlink；systemd `den.service`
（`DEN_DATA_DIR=/mnt/nas_data`，`DEN_STATIC_DIR=/opt/den/current/frontend/dist`，:8000）。
健康检查失败 ops-panel 自动回退上一版。入口：https://edge.tail260d93.ts.net/den/（LAN：http://edge.lan/den/）。

本地裸跑（开发）：`cd backend && cargo run`，前端 `bun dev` 代理 /api，产物托管路径默认仓内 `frontend/dist`。

### 目标机一次性准备（网络共享设置）

设置页会直接管理 Samba / nfs-ganesha / 远程挂载，新部署机需要预先做好：

- Samba：在 `/etc/samba/smb.conf` 的 `[global]` 加 `include = /etc/samba/den-shares.conf`；原有自定义共享可先迁到该文件。
- NFS：`apt install nfs-ganesha nfs-ganesha-vfs rpcbind cifs-utils`；`/etc/ganesha/ganesha.conf` 写入
  `NFS_CORE_PARAM { mount_path_pseudo = true; Enable_UDP = false; }` 和 `%include "/etc/ganesha/den-exports.conf"`。
- LXC 容器（本机 112）：`features: mount=nfs;nfs4;cifs`；自定义 seccomp profile 去掉 `open_by_handle_at errno 1`
  （nfs-ganesha VFS FSAL 需要 `open_by_handle_at`，否则挂载后读目录报 I/O error）。
- Den 以 root 运行；后端远程挂载命令会带 `LIBMOUNT_FORCE_MOUNT2=always` 规避新 mount API 的 AppArmor move 限制。

## 环境变量

| 变量 | 默认值 | 说明 |
|---|---|---|
| `PORT` | `8000` | 后端监听端口 |
| `DEN_DATA_DIR` | `/mnt/nas_data` | 文件浏览根目录 |
| `DEN_STATIC_DIR` | `<仓>/frontend/dist` | 前端产物目录（部署机必须显式设，指向 `/opt/den/current/frontend/dist`） |
| `DEN_MOVIES_DIR` | `影视` | 影视库目录（相对 DEN_DATA_DIR，拒绝绝对路径/..） |
| `DEN_CACHE_DIR` | `<系统临时目录>/den/thumbs` | 缩略图磁盘缓存目录（数据目录保持只读，重启后按需重建） |
| `DEN_MOUNTS_BASE` | `网络挂载` | 远程挂载根目录（相对 DEN_DATA_DIR，拒绝绝对路径/..） |
| `DEN_SMB_SHARES_CONF` | `/etc/samba/den-shares.conf` | Samba 托管共享配置（主 smb.conf 用 include 引入） |
| `DEN_NFS_EXPORTS_CONF` | `/etc/ganesha/den-exports.conf` | nfs-ganesha 托管导出配置（ganesha.conf 用 %include 引入） |
| `DEN_REMOTE_MOUNTS_FILE` | `/etc/den/remote-mounts.json` | 远程挂载配置（含 SMB 密码，0600） |
| `RUST_LOG` | `den_server=debug,tower_http=info` | 日志级别 |

## 规划

- 📁 文件：✅ 目录浏览 / 下载 / 图片预览 / 上传 / 文件夹 zip 打包下载 / 递归搜索 / 新建文件夹 / 重命名 / 删除（只写操作限数据目录内，防路径穿越）
- 🏠 主页：✅ 桌面式入口（应用图标 + 顶部状态栏，双击打开）
- 🎬 影视库：✅ v0 库目录扫描（DEN_MOVIES_DIR，BFS 浅层优先）+ Range 在线播放（206 拖动进度条）；后续：元数据刮削、字幕、转码兼容
- 🖼️ 相册：✅ v1 递归照片扫描（目录自动分组）+ 磁盘缓存缩略图（EXIF 方向矫正，解码失败回退原图）+ 瀑布流 + 灯箱浏览（键盘翻页/下载）；后续：EXIF 拍摄时间线、上传、手机端同步
- ⚙️ 设置：✅ 网络共享管理（SMB 共享/用户管理、NFS 导出 + nfs-ganesha、远程 SMB/NFS 挂载到「文件」）

## API 契约

接口清单与字段见 `docs/api.md`；接口/字段/行为改动必须同步该文档。
