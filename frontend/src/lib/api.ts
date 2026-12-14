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
