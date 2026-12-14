import { useEffect, useMemo, useState } from 'react'
import { Link, useSearchParams } from 'react-router-dom'
import {
  type Entry,
  type ListResponse,
  downloadUrl,
  formatSize,
  formatTime,
  isImage,
  listFiles,
  rawUrl,
} from '../lib/api'
import '../App.css'

type SortKey = 'name' | 'size' | 'time'

function Files() {
  const [params, setParams] = useSearchParams()
  const path = params.get('path') ?? ''
  const [data, setData] = useState<ListResponse | null>(null)
  const [error, setError] = useState('')
  const [loading, setLoading] = useState(true)
  const [sort, setSort] = useState<SortKey>('name')
  const [preview, setPreview] = useState<Entry | null>(null)

  useEffect(() => {
    let cancelled = false
    setLoading(true)
    setError('')
    listFiles(path)
      .then((d) => {
        if (!cancelled) {
          setData(d)
          setLoading(false)
        }
      })
      .catch((e: Error) => {
        if (!cancelled) {
          setData(null)
          setError(e.message)
          setLoading(false)
        }
      })
    return () => {
      cancelled = true
    }
  }, [path])

  // 服务端已保证目录在前；这里按用户选择重排文件部分
  const entries = useMemo(() => {
    const list = data ? [...data.entries] : []
    if (sort === 'size') list.sort((a, b) => (a.kind === b.kind ? b.size - a.size : a.kind.localeCompare(b.kind)))
    if (sort === 'time') list.sort((a, b) => (a.kind === b.kind ? b.modified - a.modified : a.kind.localeCompare(b.kind)))
    return list
  }, [data, sort])

  const segments = path.split('/').filter(Boolean)
  const go = (rel: string) => setParams(rel ? { path: rel } : {})
  const openDir = (name: string) => go(path ? `${path}/${name}` : name)

  return (
    <main className="files">
      <header className="files-head">
        <Link to="/" className="files-back">← 首页</Link>
        <nav className="crumbs">
          <button className="crumb" onClick={() => go('')}>
            {data?.root_name ?? '文件'}
          </button>
          {segments.map((seg, i) => (
            <button
              key={i}
              className="crumb"
              disabled={i === segments.length - 1}
              onClick={() => go(segments.slice(0, i + 1).join('/'))}
            >
              <span className="crumb-sep">/</span>
              {seg}
            </button>
          ))}
        </nav>
        <select value={sort} onChange={(e) => setSort(e.target.value as SortKey)} className="files-sort">
          <option value="name">按名称</option>
          <option value="size">按大小</option>
          <option value="time">按时间</option>
        </select>
      </header>

      {loading && <p className="files-hint">加载中…</p>}
      {error && <p className="files-hint files-error">{error}</p>}
      {!loading && !error && entries.length === 0 && <p className="files-hint">空目录</p>}

      {!loading && !error && entries.length > 0 && (
        <ul className="files-list">
          {entries.map((e) => (
            <li key={e.name} className={`file-row ${e.kind}`}>
              {e.kind === 'dir' ? (
                <button className="file-name" onClick={() => openDir(e.name)}>📁 {e.name}</button>
              ) : isImage(e.name) ? (
                <button className="file-name" onClick={() => setPreview(e)}>🖼️ {e.name}</button>
              ) : (
                <a className="file-name" href={downloadUrl(path, e.name)} download={e.name}>📄 {e.name}</a>
              )}
              <span className="file-size">{e.kind === 'dir' ? '-' : formatSize(e.size)}</span>
              <span className="file-time">{formatTime(e.modified)}</span>
              {e.kind === 'file' && (
                <a className="file-dl" href={downloadUrl(path, e.name)} download={e.name} title="下载">⬇</a>
              )}
            </li>
          ))}
        </ul>
      )}

      {preview && (
        <div className="preview-mask" onClick={() => setPreview(null)}>
          <div className="preview-card" onClick={(e) => e.stopPropagation()}>
            <header className="preview-head">
              <span className="preview-title">{preview.name}</span>
              <span className="preview-actions">
                <a href={downloadUrl(path, preview.name)} download={preview.name}>下载</a>
                <button onClick={() => setPreview(null)}>✕</button>
              </span>
            </header>
            <img src={rawUrl(path, preview.name)} alt={preview.name} />
          </div>
        </div>
      )}
    </main>
  )
}

export default Files
