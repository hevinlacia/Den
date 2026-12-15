# Den API 契约

所有接口前缀 `/api`，JSON UTF-8。路径参数 `path` 均为相对 `DEN_DATA_DIR` 的相对路径（根目录传空）。
后端统一做路径安全校验：拒绝绝对路径、`..` 分段、canonicalize 后逃逸数据目录的符号链接。

错误响应统一格式：`{ "error": "中文提示" }`。

| 状态码 | 含义 |
|---|---|
| 400 | 参数非法 / 非法文件名 / 不是目录 |
| 404 | 路径不存在 |
| 409 | 同名条目已存在 |

## 文件浏览

### GET /api/files?path=

列目录。目录在前、名称升序；隐藏文件（`.` 开头）不返回。

```json
{
  "path": "图片",
  "root_name": "nas_data",
  "entries": [
    { "name": "画师作品", "kind": "dir", "size": 0, "modified": 1752829600 },
    { "name": "pic1.jpg", "kind": "file", "size": 10240, "modified": 1752829600 }
  ]
}
```

### GET /api/files/raw?path=

inline 读文件（图片预览/视频播放等），MIME 由 mime_guess 推断。
支持 HTTP Range（视频拖动进度条）：`bytes=start-end`/`start-`/`-suffix` 单段范围 → 206 + `Content-Range`；
越界 → 416；语法非法（含多段范围）→ 忽略并回全量 200；响应带 `Accept-Ranges: bytes`。

### GET /api/files/download?path=

attachment 下载单文件，`Content-Disposition` 带 RFC 5987 UTF-8 文件名。

### GET /api/files/zip?path=

目录在线打包 zip 下载（含子目录，跳过隐藏文件；archive 内路径前缀为目录名）。
服务端先压缩到临时文件再流式回传，响应结束后临时文件自动删除。

### GET /api/files/search?path=&q=&kind=

在 `path` 子树内递归按文件名搜索（大小写不敏感的包含匹配，跳过隐藏文件）。
- 遍历方式：BFS 层序，**浅层命中优先**，不被深层大目录淹没；不跟随符号链接
- `kind` 可选：`dir` / `file` / 缺省（全部），非法值 400
- 最多返回 200 条（`truncated: true` 表示被截断）；扫描上限 20 万条目、深度上限 32 层
- `scanned` 返回实际扫描条目数，供前端展示

```json
{
  "path": "图片",
  "query": "pic",
  "kind": "all",
  "truncated": false,
  "scanned": 3452,
  "results": [
    { "parent": "画师作品", "name": "pic2.jpg", "kind": "file", "size": 2048, "modified": 1752829600 }
  ]
}
```

`parent` 为命中项所在目录相对搜索起点的路径（搜索起点下为 `""`），前端用 `path + parent` 拼导航目标。

## 写操作

### POST /api/files/upload?path=目标目录

multipart/form-data，文件字段名固定 `files`（可多个）。同名文件覆盖。
文件名取客户端文件名最后一段并校验（拒绝 `..`、路径分隔符、`.` 开头等）。
请求体上限 2GB。成功：`{ "saved": 2 }`。

### POST /api/files/mkdir

Body：`{ "path": "父目录", "name": "新目录名" }` → 201；重名 409。

### POST /api/files/rename

Body：`{ "path": "父目录", "name": "旧名", "new_name": "新名" }` → 204；目标已存在 409。
仅支持同目录内重命名。

### POST /api/files/delete

Body：`{ "path": "父目录", "name": "条目名" }` → 204。
目录递归删除；符号链接只删链接本身（symlink_metadata，不解引用）。

## 影视库

### GET /api/movies

扫描库目录（`DEN_MOVIES_DIR`，相对数据目录，默认 `影视`）下的视频文件。
BFS 浅层优先，深度上限 4，跳过隐藏文件，不跟随符号链接；
结果上限 500（`truncated: true`），扫描上限 5 万条目；按（目录，文件名）排序。
库目录不存在返回空列表（非报错）。视频扩展名：mp4/mkv/avi/mov/wmv/flv/webm/m4v/ts/rmvb/rm/mpg/mpeg/3gp。

```json
{
  "root": "影视",
  "truncated": false,
  "movies": [
    {
      "path": "影视/电影/foo.mkv",
      "parent": "电影",
      "name": "foo.mkv",
      "size": 2147483648,
      "modified": 1752829600
    }
  ]
}
```

播放：前端 `<video src=/api/files/raw?path=<movie.path>>`（Range 支持，可拖动进度条）。

## 相册

### GET /api/photos?path=

递归扫描 `path` 子树（缺省数据根）下的照片文件。BFS 层序（浅层优先），深度上限 16，跳过隐藏文件，不跟随符号链接；结果上限 2 万条（`truncated: true`），扫描上限 20 万条目；按（目录，文件名）排序。识别扩展名：jpg/jpeg/png/gif/webp/bmp/tif/tiff/heic/heif/avif。

```json
{
  "root": "",
  "root_name": "nas_data",
  "truncated": false,
  "photos": [
    {
      "path": "图片/2024/a.jpg",
      "dir": "2024",
      "name": "a.jpg",
      "size": 20480,
      "modified": 1752829600
    }
  ]
}
```

`dir` 为照片所在目录相对扫描根的路径（扫描根下为 `""`），前端按其分组展示。

### GET /api/photos/thumb?path=&size=

生成缩略图（JPEG，等比缩到 `size` 框内；默认 400，范围 64–1024）。

- 磁盘缓存：`DEN_CACHE_DIR`（默认 `<系统临时目录>/den/thumbs`），文件名含路径哈希 + mtime + size，原图变更自动失效；首次访问解码，之后直接回缓存
- EXIF 方向自动矫正（JPEG）；解码在阻塞线程池执行，不阻塞 async worker
- 扩展名不可解码（heic/heif/avif）或解码失败：回退返回原图 bytes（MIME 按扩展名推断），由浏览器自行决定能否显示
- 响应头：`Content-Type: image/jpeg`、`Cache-Control: public, max-age=86400`（回退原图时为对应 MIME）

## 网络共享（设置页）

设置页 `/settings` 的数据面。Den 以 root 运行，写操作会直接改系统配置并 reload 对应服务。

- SMB：生成 Samba include 配置 `DEN_SMB_SHARES_CONF`（默认 `/etc/samba/den-shares.conf`），写前用 `testparm` 校验，失败回滚；成功后 `systemctl reload smbd`。共享路径只允许 `DEN_DATA_DIR` 内已存在目录。
- NFS：生成 nfs-ganesha include 配置 `DEN_NFS_EXPORTS_CONF`（默认 `/etc/ganesha/den-exports.conf`），成功后 `systemctl reload nfs-ganesha`。导出名即 NFSv4 pseudo 路径 `/<name>`。
- 远程挂载：配置存 `DEN_REMOTE_MOUNTS_FILE`（默认 `/etc/den/remote-mounts.json`，0600，含 SMB 密码，接口不回传密码）；挂载点 `<DEN_DATA_DIR>/<DEN_MOUNTS_BASE>/<name>`（默认 `网络挂载/<name>`），挂载内容直接出现在文件接口中；Den 启动时后台自动重挂。

错误响应沿用 `{ "error": "中文提示" }`；新增状态：403 非法路径、502 外部命令（mount/systemctl）失败、502 也可能表示「配置已保存但挂载失败」。

### GET /api/shares/smb

返回 Samba 服务状态、托管共享列表与 SMB 用户列表（不返回密码）。

```json
{
  "services": { "smbd": "active", "nmbd": "active" },
  "shares": [
    {
      "name": "nas_data",
      "path": "",
      "read_only": false,
      "guest_ok": false,
      "valid_users": ["nas"],
      "comment": ""
    }
  ],
  "users": [{ "name": "nas", "unix": true }]
}
```

`path` 相对数据目录，`""` 表示数据根目录；`unix` 表示是否存在本地 Unix 账号。

### POST /api/shares/smb

Body：`{ name, path, read_only, guest_ok, valid_users: string[], comment }` → 201 `SmbShare`；重名 409。
共享名校验：字母数字开头、仅 `._-`、≤32、不能是 `global/homes/printers`。

### PUT /api/shares/smb/{name}

Body 同 POST（`name` 忽略），更新指定共享 → 200 `SmbShare`；不存在 404。

### DELETE /api/shares/smb/{name}

删除共享 → 204；不存在 404。

### POST /api/shares/smb/users

Body：`{ "username": "bob", "password": "secret123" }` → 204。
用户名为小写字母/数字/`_`/`-`（≤32）；密码 6–128 字符。本地无该账号时自动 `useradd`（nologin）；通过 `smbpasswd` 新增或修改密码；系统账号（UID < 1000）拒绝。

### DELETE /api/shares/smb/users/{username}

删除 SMB 账号（并尝试删除对应本地账号）→ 204；仍被共享 `valid_users` 引用时 409。

### GET /api/shares/nfs

```json
{
  "services": { "nfs_ganesha": "active", "rpcbind": "active" },
  "exports": [
    {
      "id": 1,
      "name": "nas_data",
      "path": "",
      "clients": "192.168.6.0/24",
      "read_only": false,
      "root_squash": true
    }
  ]
}
```

`name` 即 NFSv4 pseudo 路径 `/<name>`；`clients` 逗号分隔，支持 `*` / IPv4 / IPv6 / CIDR。

### POST /api/shares/nfs

Body：`{ name, path, clients, read_only, root_squash }` → 201 `NfsExport`；重名 409。`root_squash` 缺省 `true`。

### PUT /api/shares/nfs/{name}

Body 同 POST（`name` 忽略）→ 200 `NfsExport`；不存在 404。

### DELETE /api/shares/nfs/{name}

→ 204；不存在 404。

### GET /api/shares/mounts

```json
{
  "base": "网络挂载",
  "mounts": [
    {
      "name": "office_nas",
      "protocol": "smb",
      "host": "192.168.6.10",
      "remote_path": "share",
      "username": "user",
      "has_password": true,
      "read_only": false,
      "mounted": true,
      "mount_point": "网络挂载/office_nas"
    }
  ]
}
```

`protocol` 仅 `smb` / `nfs`；`mount_point` 可直接传给文件接口 `path`。

### POST /api/shares/mounts

Body：`{ name, protocol, host, remote_path, username?, password?, read_only }`。
- SMB：`remote_path` 为共享名（不含 `/`）；`username` 留空为访客挂载；密码写入 `0600` 凭据文件后由 `mount.cifs` 使用，不出现在命令行。
- NFS：`remote_path` 为导出路径（以 `/` 开头，如 `/nas_data`）；忽略用户名/密码。

保存配置后立即挂载：成功 201 `MountInfo`；挂载失败 502（配置已保存，`error` 说明原因）。重名 409。

### PUT /api/shares/mounts/{name}

Body 同 POST（`name` 忽略；`password` 省略表示保留原密码）；先卸载旧挂载再保存并重挂 → 200 `MountInfo`；卸载被占用 409。

### DELETE /api/shares/mounts/{name}

先卸载再删除配置/凭据文件/空挂载点 → 204。

### POST /api/shares/mounts/{name}/mount

重新挂载 → 200 `MountInfo`；失败 502。

### POST /api/shares/mounts/{name}/unmount

卸载 → 204；被占用 409。

## 系统

### GET /api/health

`{ "name": "Den", "status": "ok", "version": "0.1.0" }`
