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

## 生产部署

```bash
cd frontend && bun run build    # 产物输出到 frontend/dist
cd backend && cargo build --release
# den-server 会自动托管 frontend/dist（SPA fallback），单进程即可服务前后端
```

## 环境变量

| 变量 | 默认值 | 说明 |
|---|---|---|
| `PORT` | `8000` | 后端监听端口 |
| `DEN_DATA_DIR` | `/mnt/nas_data` | 文件浏览根目录 |
| `RUST_LOG` | `den_server=debug,tower_http=info` | 日志级别 |

## 规划

- 📁 文件：✅ 目录浏览 / 下载 / 图片预览（只读，防路径穿越）；后续：上传、重命名、删除
- 🎬 影视库：NAS 目录扫描、元数据刮削、在线播放（需 Range 请求支持）
- 🖼️ 相册：照片管理、手机端同步
