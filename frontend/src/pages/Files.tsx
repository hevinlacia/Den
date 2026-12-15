import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { Link, useSearchParams } from 'react-router-dom'
import {
  type Entry,
  type ListResponse,
  type SearchHit,
  type SearchKind,
  deleteEntry,
  downloadUrl,
  formatSize,
  formatTime,
  isImage,
  listFiles,
  mkdir,
  rawUrl,
  renameEntry,
  searchFiles,
  uploadFiles,
  zipUrl,
} from '../lib/api'
import '../App.css'

type SortKey = 'name' | 'size' | 'time'
type Dialog =
  | { mode: 'mkdir' }
  | { mode: 'rename'; name: string }
  | null

function Files() {
  const [params, setParams] = useSearchParams()
  const path = params.get('path') ?? ''
  const [data, setData] = useState<ListResponse | null>(null)
  const [error, setError] = useState('')
  const [loading, setLoading] = useState(true)
  const [sort, setSort] = useState<SortKey>('name')
  const [preview, setPreview] = useState<Entry | null>(null)

  // 工具栏状态
  const [query, setQuery] = useState('')
  const [searchKind, setSearchKind] = useState<SearchKind>('all')
  const [searchResult, setSearchResult] = useState<{ q: string; kind: SearchKind; data: SearchHit[]; truncated: boolean; scanned: number } | null>(null)
  const [uploadPct, setUploadPct] = useState<number | null>(null)
  const [actionError, setActionError] = useState('')
  const [dragOver, setDragOver] = useState(false)
  const [dialog, setDialog] = useState<Dialog>(null)
  const [dialogValue, setDialogValue] = useState('')
  const fileInputRef = useRef<HTMLInputElement>(null)

  const refresh = useCallback(() => {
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

  useEffect(refresh, [refresh])

  // 搜索：输入防抖 400ms；清空输入框即退出搜索模式（展示层用 activeQuery 派生，不额外清 state）
  const activeQuery = query.trim()
  const searching =
    Boolean(activeQuery) &&
    (!searchResult || searchResult.q !== activeQuery || searchResult.kind !== searchKind)

  useEffect(() => {
    const q = query.trim()
    if (!q) return
    const t = setTimeout(() => {
      searchFiles(path, q, searchKind)
        .then((r) =>
          setSearchResult({ q, kind: r.kind, data: r.results, truncated: r.truncated, scanned: r.scanned }),
        )
        .catch((e: Error) => setActionError(e.message))
    }, 400)
    return () => clearTimeout(t)
  }, [query, searchKind, path])

  const entries = useMemo(() => {
    const list = data ? [...data.entries] : []
    if (sort === 'size') list.sort((a, b) => (a.kind === b.kind ? b.size - a.size : a.kind.localeCompare(b.kind)))
    if (sort === 'time') list.sort((a, b) => (a.kind === b.kind ? b.modified - a.modified : a.kind.localeCompare(b.kind)))
    return list
  }, [data, sort])

  const segments = path.split('/').filter(Boolean)
  const go = (rel: string) => {
    setQuery('')
    setParams(rel ? { path: rel } : {})
  }
  const openDir = (name: string) => go(path ? `${path}/${name}` : name)

  const doUpload = useCallback(
    (files: File[]) => {
      if (files.length === 0) return
      setActionError('')
      setUploadPct(0)
      uploadFiles(path, files, setUploadPct)
        .then(() => {
          // 简单延时让 100% 可见
          setTimeout(() => setUploadPct(null), 400)
          refresh()
        })
        .catch((e: Error) => {
          setUploadPct(null)
          setActionError(`上传失败：${e.message}`)
        })
    },
    [path, refresh],
  )

  const pickFiles = () => fileInputRef.current?.click()

  const onDrop = (e: React.DragEvent) => {
    e.preventDefault()
    setDragOver(false)
    doUpload(Array.from(e.dataTransfer.files))
  }

  const runMkdir = () => {
    const name = dialogValue.trim()
    if (!name) return
    mkdir(path, name)
      .then(() => {
        setDialog(null)
        refresh()
      })
      .catch((e: Error) => setActionError(`新建失败：${e.message}`))
  }

  const runRename = (oldName: string) => {
    const newName = dialogValue.trim()
    if (!newName || newName === oldName) {
      setDialog(null)
      return
    }
    renameEntry(path, oldName, newName)
      .then(() => {
        setDialog(null)
        refresh()
      })
      .catch((e: Error) => setActionError(`重命名失败：${e.message}`))
  }

  const runDelete = (e: Entry | SearchHit) => {
    const label = e.kind === 'dir' ? `文件夹「${e.name}」及其全部内容` : `文件「${e.name}」`
    if (!window.confirm(`确定删除${label}吗？此操作不可恢复。`)) return
    setActionError('')
    deleteEntry(path, e.name)
      .then(refresh)
      .catch((err: Error) => setActionError(`删除失败：${err.message}`))
  }

  const openDialog = (mode: 'mkdir' | 'rename', name = '') => {
    setDialogValue(name)
    setDialog(mode === 'mkdir' ? { mode } : { mode, name })
  }

  const searchRootLabel = data?.root_name ?? '文件'

  return (
    <main
      className="files"
      onDragOver={(e) => {
        e.preventDefault()
        if (uploadPct === null) setDragOver(true)
      }}
      onDragLeave={(e) => {
        if (e.currentTarget === e.target) setDragOver(false)
      }}
      onDrop={onDrop}
    >
      <header className="files-head">
        <Link to="/" className="files-back">← 首页</Link>
        <nav className="crumbs">
          <button className="crumb" onClick={() => go('')}>
            {searchRootLabel}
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
        <div className="files-tools">
          <input
            className="search-input"
            type="search"
            placeholder="搜索当前目录…"
            value={query}
            onChange={(e) => setQuery(e.target.value)}
          />
          <select
            className="files-sort"
            value={searchKind}
            onChange={(e) => setSearchKind(e.target.value as SearchKind)}
            title="搜索结果类型"
          >
            <option value="all">全部类型</option>
            <option value="dir">仅文件夹</option>
            <option value="file">仅文件</option>
          </select>
          <select value={sort} onChange={(e) => setSort(e.target.value as SortKey)} className="files-sort">
            <option value="name">按名称</option>
            <option value="size">按大小</option>
            <option value="time">按时间</option>
          </select>
          <button className="btn" onClick={() => openDialog('mkdir')}>新建文件夹</button>
          <button className="btn btn-primary" onClick={pickFiles}>上传</button>
          <input
            ref={fileInputRef}
            type="file"
            multiple
            hidden
            onChange={(e) => {
              doUpload(Array.from(e.target.files ?? []))
              e.target.value = ''
            }}
          />
        </div>
      </header>

      {uploadPct !== null && (
        <div className="upload-bar-wrap">
          <div className="upload-bar" style={{ width: `${uploadPct}%` }} />
          <span className="upload-bar-text">上传中 {uploadPct}%</span>
        </div>
      )}
      {actionError && <p className="files-hint files-error">{actionError}</p>}

      {searchResult && activeQuery === searchResult.q && searchKind === searchResult.kind && (
        <div className="search-banner">
          搜索「{searchResult.q}」：{searchResult.data.length} 个结果
          {searchResult.truncated
            ? `（结果已达上限，扫描了 ${formatCount(searchResult.scanned)} 项；可换更精确关键词或缩小目录范围）`
            : ` · 已扫描 ${formatCount(searchResult.scanned)} 项`}
          <button className="search-clear" onClick={() => setQuery('')}>✕ 退出搜索</button>
        </div>
      )}
      {searching && <p className="files-hint">搜索中…</p>}

      {loading && !(searchResult && activeQuery === searchResult.q) && <p className="files-hint">加载中…</p>}
      {error && !(searchResult && activeQuery === searchResult.q) && <p className="files-hint files-error">{error}</p>}
      {!loading && !error && !(searchResult && activeQuery === searchResult.q) && entries.length === 0 && <p className="files-hint">空目录</p>}

      {searchResult && activeQuery === searchResult.q && searchKind === searchResult.kind && searchResult.data.length === 0 && !searching && (
        <p className="files-hint">没有匹配「{searchResult.q}」的{kindLabel(searchKind)}</p>
      )}

      {searchResult && activeQuery === searchResult.q && searchKind === searchResult.kind && searchResult.data.length > 0 && (
        <ul className="files-list">
          {searchResult.data.map((hit) => (
            <li key={`${hit.parent}/${hit.name}`} className={`file-row ${hit.kind}`}>
              <span className="hit-dir">
                <button className="crumb" onClick={() => go(joinRel(path, hit.parent))}>
                  {joinRel(path, hit.parent) || searchRootLabel}/
                </button>
              </span>
              {hit.kind === 'dir' ? (
                <button className="file-name" onClick={() => go(joinRel(path, hit.parent, hit.name))}>📁 {hit.name}</button>
              ) : (
                <a className="file-name" href={downloadUrl(joinRel(path, hit.parent), hit.name)} download={hit.name}>📄 {hit.name}</a>
              )}
              <span className="file-size">{hit.kind === 'dir' ? '-' : formatSize(hit.size)}</span>
              <span className="file-time">{formatTime(hit.modified)}</span>
            </li>
          ))}
        </ul>
      )}

      {!loading && !error && !searchResult && entries.length > 0 && (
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
              <span className="file-actions">
                {e.kind === 'file' ? (
                  <a className="file-act" href={downloadUrl(path, e.name)} download={e.name} title="下载">⬇</a>
                ) : (
                  <a className="file-act" href={zipUrl(path ? `${path}/${e.name}` : e.name)} title="打包下载为 zip">📦</a>
                )}
                <button className="file-act" onClick={() => openDialog('rename', e.name)} title="重命名">✏️</button>
                <button className="file-act file-act-danger" onClick={() => runDelete(e)} title="删除">🗑</button>
              </span>
            </li>
          ))}
        </ul>
      )}

      {dragOver && uploadPct === null && (
        <div
          className="drop-overlay"
          onDragOver={(e) => e.preventDefault()}
          onDrop={onDrop}
        >
          <div className="drop-card">松开鼠标，上传到当前目录</div>
        </div>
      )}

      {dialog && (
        <div className="modal-mask" onClick={() => setDialog(null)}>
          <div className="modal" onClick={(e) => e.stopPropagation()}>
            <h3 className="modal-title">{dialog.mode === 'mkdir' ? '新建文件夹' : `重命名「${dialog.name}」`}</h3>
            <input
              className="modal-input"
              autoFocus
              value={dialogValue}
              placeholder={dialog.mode === 'mkdir' ? '文件夹名称' : '新名称'}
              onChange={(e) => setDialogValue(e.target.value)}
              onKeyDown={(e) => {
                if (e.key === 'Enter') {
                  if (dialog.mode === 'mkdir') runMkdir()
                  else runRename(dialog.name)
                }
                if (e.key === 'Escape') setDialog(null)
              }}
            />
            <div className="modal-actions">
              <button className="btn" onClick={() => setDialog(null)}>取消</button>
              <button
                className="btn btn-primary"
                onClick={() => (dialog.mode === 'mkdir' ? runMkdir() : runRename(dialog.name))}
              >
                确定
              </button>
            </div>
          </div>
        </div>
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

/** 拼接相对路径（可变参数段，过滤空段） */
function joinRel(...parts: string[]): string {
  return parts.filter(Boolean).join('/')
}

/** 搜索类型过滤的中文标签（空结果提示用） */
function kindLabel(kind: SearchKind): string {
  if (kind === 'dir') return '文件夹'
  return '文件'
}

/** 条目数展示（万位缩写） */
function formatCount(n: number): string {
  if (n >= 10_000) return `${(n / 10_000).toFixed(1)} 万`
  return String(n)
}

export default Files
