export type Entry = {
  name: string
  kind: 'dir' | 'file'
  /** 字节数（目录为 0） */
  size: number
  /** 修改时间，Unix 时间戳（秒） */
  modified: number
}

export type ListResponse = {
  /** 相对数据目录的路径，根目录为 "" */
  path: string
  /** 数据目录名（面包屑根节点） */
  root_name: string
  entries: Entry[]
}

/**
 * API 前缀：跟随 vite base（本地开发 = /，edge 子路径部署 = /den/）。
 * fetch 用绝对路径 /api 会绕过部署前缀，必须拼上 base。
 */
export const apiBase = import.meta.env.BASE_URL.endsWith('/')
  ? import.meta.env.BASE_URL
  : `${import.meta.env.BASE_URL}/`

async function getJson<T>(url: string): Promise<T> {
  const res = await fetch(url)
  if (!res.ok) {
    let message = `HTTP ${res.status}`
    try {
      const body = await res.json()
      if (body?.error) message = body.error
    } catch {
      /* 非 JSON 响应，保留默认信息 */
    }
    throw new Error(message)
  }
  return res.json()
}

export function listFiles(path: string): Promise<ListResponse> {
  return getJson<ListResponse>(`${apiBase}api/files?path=${encodeURIComponent(path)}`)
}

function entryPath(parent: string, name: string): string {
  return parent ? `${parent}/${name}` : name
}

/** 文件 inline 访问（图片预览等） */
export const rawUrl = (parent: string, name: string) =>
  `${apiBase}api/files/raw?path=${encodeURIComponent(entryPath(parent, name))}`

/** 文件下载 */
export const downloadUrl = (parent: string, name: string) =>
  `${apiBase}api/files/download?path=${encodeURIComponent(entryPath(parent, name))}`

/** 目录打包 zip 下载 */
export const zipUrl = (dir: string) =>
  `${apiBase}api/files/zip?path=${encodeURIComponent(dir)}`

/** 按相对数据目录的完整路径取 inline 资源（影视播放用，支持 Range） */
export const rawPathUrl = (path: string) =>
  `${apiBase}api/files/raw?path=${encodeURIComponent(path)}`

/** 按相对数据目录的完整路径下载 */
export const downloadPathUrl = (path: string) =>
  `${apiBase}api/files/download?path=${encodeURIComponent(path)}`

export type Photo = {
  /** 相对数据目录的完整路径（thumb/raw 直接用） */
  path: string
  /** 所在目录（相对扫描根，扫描根下为 ""），分组展示用 */
  dir: string
  name: string
  size: number
  modified: number
}

export type PhotosResponse = {
  /** 扫描根目录（相对数据目录，数据根为 ""） */
  root: string
  /** 数据目录名（根分组展示用） */
  root_name: string
  truncated: boolean
  photos: Photo[]
}

/** 相册递归扫描 */
export function listPhotos(path = ''): Promise<PhotosResponse> {
  return getJson<PhotosResponse>(`${apiBase}api/photos?path=${encodeURIComponent(path)}`)
}

/** 缩略图（JPEG，服务端磁盘缓存；解码失败回退原图） */
export const thumbUrl = (path: string, size = 400) =>
  `${apiBase}api/photos/thumb?path=${encodeURIComponent(path)}&size=${size}`

export type Movie = {
  /** 相对数据目录的路径（raw 播放直接用） */
  path: string
  /** 相对库根目录的目录（分组展示），库根下为 "" */
  parent: string
  name: string
  size: number
  modified: number
}

export type MoviesResponse = {
  /** 库根目录（相对数据目录，如 "影视"） */
  root: string
  truncated: boolean
  movies: Movie[]
}

/** 影视库扫描 */
export function listMovies(): Promise<MoviesResponse> {
  return getJson<MoviesResponse>(`${apiBase}api/movies`)
}

async function apiJson<T>(url: string, method = 'GET', body?: unknown): Promise<T> {
  const res = await fetch(url, {
    method,
    headers: body !== undefined ? { 'Content-Type': 'application/json' } : undefined,
    body: body !== undefined ? JSON.stringify(body) : undefined,
  })
  if (!res.ok) {
    let message = `HTTP ${res.status}`
    try {
      const data = await res.json()
      if (data?.error) message = data.error
    } catch {
      /* 非 JSON 响应，保留默认信息 */
    }
    throw new Error(message)
  }
  if (res.status === 204) return undefined as T
  return res.json()
}

/* ---- 设置：网络共享 ---- */

export type SmbShare = {
  name: string
  /** 相对数据目录的路径，"" = 数据根目录 */
  path: string
  read_only: boolean
  guest_ok: boolean
  valid_users: string[]
  comment: string
}

export type SmbShareInput = {
  name?: string
  path: string
  read_only: boolean
  guest_ok: boolean
  valid_users: string[]
  comment: string
}

export type SmbUser = { name: string; unix: boolean }

export type SmbListResponse = {
  services: { smbd: string; nmbd: string }
  shares: SmbShare[]
  users: SmbUser[]
}

export const listSmbShares = () => apiJson<SmbListResponse>(`${apiBase}api/shares/smb`)

export const createSmbShare = (input: SmbShareInput) =>
  apiJson<SmbShare>(`${apiBase}api/shares/smb`, 'POST', input)

export const updateSmbShare = (name: string, input: SmbShareInput) =>
  apiJson<SmbShare>(`${apiBase}api/shares/smb/${encodeURIComponent(name)}`, 'PUT', input)

export const deleteSmbShare = (name: string) =>
  apiJson<void>(`${apiBase}api/shares/smb/${encodeURIComponent(name)}`, 'DELETE')

export const setSmbUser = (username: string, password: string) =>
  apiJson<void>(`${apiBase}api/shares/smb/users`, 'POST', { username, password })

export const deleteSmbUser = (username: string) =>
  apiJson<void>(`${apiBase}api/shares/smb/users/${encodeURIComponent(username)}`, 'DELETE')

export type NfsExport = {
  id: number
  name: string
  path: string
  /** 允许客户端，逗号分隔：* / IP / CIDR */
  clients: string
  read_only: boolean
  root_squash: boolean
}

export type NfsExportInput = {
  name?: string
  path: string
  clients: string
  read_only: boolean
  root_squash: boolean
}

export type NfsListResponse = {
  services: { nfs_ganesha: string; rpcbind: string }
  exports: NfsExport[]
}

export const listNfsExports = () => apiJson<NfsListResponse>(`${apiBase}api/shares/nfs`)

export const createNfsExport = (input: NfsExportInput) =>
  apiJson<NfsExport>(`${apiBase}api/shares/nfs`, 'POST', input)

export const updateNfsExport = (name: string, input: NfsExportInput) =>
  apiJson<NfsExport>(`${apiBase}api/shares/nfs/${encodeURIComponent(name)}`, 'PUT', input)

export const deleteNfsExport = (name: string) =>
  apiJson<void>(`${apiBase}api/shares/nfs/${encodeURIComponent(name)}`, 'DELETE')

export type RemoteMount = {
  name: string
  protocol: 'smb' | 'nfs'
  host: string
  remote_path: string
  username: string
  has_password: boolean
  read_only: boolean
  mounted: boolean
  /** 相对数据目录的挂载点路径（文件页可访问） */
  mount_point: string
}

export type MountsResponse = { base: string; mounts: RemoteMount[] }

export type RemoteMountInput = {
  name?: string
  protocol: 'smb' | 'nfs'
  host: string
  remote_path: string
  username?: string
  password?: string
  read_only: boolean
}

export const listMounts = () => apiJson<MountsResponse>(`${apiBase}api/shares/mounts`)

export const createMount = (input: RemoteMountInput) =>
  apiJson<RemoteMount>(`${apiBase}api/shares/mounts`, 'POST', input)

export const updateMount = (name: string, input: RemoteMountInput) =>
  apiJson<RemoteMount>(`${apiBase}api/shares/mounts/${encodeURIComponent(name)}`, 'PUT', input)

export const deleteMount = (name: string) =>
  apiJson<void>(`${apiBase}api/shares/mounts/${encodeURIComponent(name)}`, 'DELETE')

export const mountOne = (name: string) =>
  apiJson<RemoteMount>(`${apiBase}api/shares/mounts/${encodeURIComponent(name)}/mount`, 'POST')

export const unmountOne = (name: string) =>
  apiJson<void>(`${apiBase}api/shares/mounts/${encodeURIComponent(name)}/unmount`, 'POST')

export type SearchHit = {
  /** 命中项所在目录（相对搜索起点的路径，根为 ""） */
  parent: string
  name: string
  kind: 'dir' | 'file'
  size: number
  modified: number
}

export type SearchResponse = {
  path: string
  query: string
  kind: 'all' | 'dir' | 'file'
  truncated: boolean
  scanned: number
  results: SearchHit[]
}

export type SearchKind = 'all' | 'dir' | 'file'

/** 递归搜索当前目录子树（BFS 浅层优先） */
export function searchFiles(path: string, q: string, kind: SearchKind = 'all'): Promise<SearchResponse> {
  return getJson<SearchResponse>(
    `${apiBase}api/files/search?path=${encodeURIComponent(path)}&q=${encodeURIComponent(q)}&kind=${kind}`,
  )
}

async function postJson(url: string, body: unknown): Promise<void> {
  const res = await fetch(url, {
    method: 'POST',
    headers: { 'Content-Type': 'application/json' },
    body: JSON.stringify(body),
  })
  if (!res.ok) {
    let message = `HTTP ${res.status}`
    try {
      const data = await res.json()
      if (data?.error) message = data.error
    } catch {
      /* 非 JSON 响应，保留默认信息 */
    }
    throw new Error(message)
  }
}

/** 新建文件夹 */
export const mkdir = (parent: string, name: string) =>
  postJson(`${apiBase}api/files/mkdir`, { path: parent, name })

/** 同目录内重命名 */
export const renameEntry = (parent: string, name: string, newName: string) =>
  postJson(`${apiBase}api/files/rename`, { path: parent, name, new_name: newName })

/** 删除文件/目录（目录递归删除） */
export const deleteEntry = (parent: string, name: string) =>
  postJson(`${apiBase}api/files/delete`, { path: parent, name })

/**
 * 上传多个文件到指定目录（XHR 以支持进度回调）。
 * 服务端同名覆盖；成功后调用方需刷新列表。
 */
export function uploadFiles(
  parent: string,
  files: File[],
  onProgress?: (pct: number) => void,
): Promise<void> {
  return new Promise((resolve, reject) => {
    const form = new FormData()
    for (const f of files) form.append('files', f, f.name)
    const xhr = new XMLHttpRequest()
    xhr.open('POST', `${apiBase}api/files/upload?path=${encodeURIComponent(parent)}`)
    xhr.upload.onprogress = (e) => {
      if (e.lengthComputable) onProgress?.(Math.round((e.loaded / e.total) * 100))
    }
    xhr.onload = () => {
      if (xhr.status >= 200 && xhr.status < 300) {
        resolve()
        return
      }
      let message = `HTTP ${xhr.status}`
      try {
        const data = JSON.parse(xhr.responseText)
        if (data?.error) message = data.error
      } catch {
        /* 非 JSON 响应 */
      }
      reject(new Error(message))
    }
    xhr.onerror = () => reject(new Error('网络错误'))
    xhr.send(form)
  })
}

export function formatSize(size: number): string {
  if (size < 1024) return `${size} B`
  const units = ['KB', 'MB', 'GB', 'TB']
  let v = size
  let i = -1
  do {
    v /= 1024
    i++
  } while (v >= 1024 && i < units.length - 1)
  return `${v.toFixed(1)} ${units[i]}`
}

export function formatTime(ts: number): string {
  if (!ts) return '-'
  return new Date(ts * 1000).toLocaleString('zh-CN', { hour12: false })
}

const IMAGE_EXTS = new Set(['jpg', 'jpeg', 'png', 'gif', 'webp', 'bmp', 'svg', 'avif'])

export function isImage(name: string): boolean {
  const ext = name.split('.').pop()?.toLowerCase() ?? ''
  return IMAGE_EXTS.has(ext)
}
