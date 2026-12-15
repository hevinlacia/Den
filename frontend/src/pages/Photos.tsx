import { useEffect, useMemo, useState } from 'react'
import { Link } from 'react-router-dom'
import {
  type Photo,
  type PhotosResponse,
  downloadPathUrl,
  formatSize,
  formatTime,
  listPhotos,
  rawPathUrl,
  thumbUrl,
} from '../lib/api'
import '../App.css'

function Photos() {
  const [data, setData] = useState<PhotosResponse | null>(null)
  const [error, setError] = useState('')
  /** 目录筛选（'' = 全部），选项来自扫描结果里出现过的目录 */
  const [album, setAlbum] = useState('')
  /** 灯箱索引（指向 flat 序列） */
  const [idx, setIdx] = useState<number | null>(null)

  useEffect(() => {
    let cancelled = false
    listPhotos()
      .then((d) => {
        if (!cancelled) setData(d)
      })
      .catch((e: Error) => {
        if (!cancelled) setError(e.message)
      })
    return () => {
      cancelled = true
    }
  }, [])

  // 分组：目录升序；组内按时间倒序、同名按文件名
  const groups = useMemo(() => {
    const map = new Map<string, Photo[]>()
    for (const p of data?.photos ?? []) {
      const list = map.get(p.dir) ?? []
      list.push(p)
      map.set(p.dir, list)
    }
    const out = [...map.entries()]
    out.sort(([a], [b]) => a.localeCompare(b))
    for (const [, list] of out) {
      list.sort((a, b) => b.modified - a.modified || a.name.localeCompare(b.name))
    }
    return out
  }, [data])

  // 应用目录筛选
  const shown = useMemo(
    () => (album ? groups.filter(([dir]) => dir === album) : groups),
    [groups, album],
  )

  // 灯箱导航用的扁平序列（与页面展示顺序一致：组序 + 组内序）
  const flat = useMemo(() => shown.flatMap(([, list]) => list), [shown])

  // 键盘导航：Esc 关闭，←/→ 翻页
  useEffect(() => {
    if (idx === null) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setIdx(null)
      if (e.key === 'ArrowLeft') setIdx((v) => (v === null ? v : Math.max(0, v - 1)))
      if (e.key === 'ArrowRight')
        setIdx((v) => (v === null ? v : Math.min(flat.length - 1, v + 1)))
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [idx, flat.length])

  const sections = useMemo(() => {
    let offset = 0
    return shown.map(([dir, list]) => {
      const items = list.map((p, k) => ({ p, i: offset + k }))
      offset += list.length
      return { dir, items }
    })
  }, [shown])

  const dirCount = (dir: string) => groups.find(([d]) => d === dir)?.[1].length ?? 0
  const cur = idx !== null ? flat[idx] : null

  return (
    <main className="photos">
      <header className="movies-head">
        <Link to="/" className="files-back">← 首页</Link>
        <h1 className="movies-title">🖼️ 相册</h1>
        <span className="movies-count">
          {data ? `${data.photos.length} 张${data.truncated ? '（已达扫描上限）' : ''}` : ''}
        </span>
        {data && groups.length > 1 && (
          <select
            className="files-sort"
            value={album}
            onChange={(e) => {
              setAlbum(e.target.value)
              setIdx(null)
            }}
          >
            <option value="">全部目录（{data.photos.length}）</option>
            {groups.map(([d]) => (
              <option key={d} value={d}>
                {d || data.root_name}（{dirCount(d)}）
              </option>
            ))}
          </select>
        )}
      </header>

      {error && <p className="files-hint files-error">{error}</p>}
      {!error && !data && <p className="files-hint">扫描中…</p>}
      {data && data.photos.length === 0 && (
        <div className="movies-empty">
          <p>数据目录里还没有照片文件。</p>
          <p className="movies-empty-sub">
            把照片（jpg/png/gif/webp/heic 等）放进 NAS 数据目录即可，子目录会自动按相册分组。
          </p>
        </div>
      )}

      {sections.map(({ dir, items }) => (
        <section key={dir} className="movies-group">
          <h2 className="movies-group-name">
            {dir || data?.root_name || '照片'}
            <span className="album-count"> · {items.length} 张</span>
          </h2>
          <div className="gallery">
            {items.map(({ p, i }) => (
              <button
                key={p.path}
                className="photo-cell"
                title={p.name}
                onClick={() => setIdx(i)}
              >
                <img src={thumbUrl(p.path)} alt={p.name} loading="lazy" />
              </button>
            ))}
          </div>
        </section>
      ))}

      {cur && idx !== null && (
        <div className="player-mask" onClick={() => setIdx(null)}>
          <div className="player-card lightbox-card" onClick={(e) => e.stopPropagation()}>
            <header className="player-head">
              <span className="player-title" title={cur.path}>🖼️ {cur.name}</span>
              <span className="preview-actions">
                <span className="player-path">
                  {cur.dir || data?.root_name} · {formatSize(cur.size)} · {formatTime(cur.modified)}
                </span>
                <a href={downloadPathUrl(cur.path)} download={cur.name}>下载</a>
                <button onClick={() => setIdx(null)}>✕</button>
              </span>
            </header>
            {/* key 换图时强制重新加载 */}
            <img key={cur.path} className="lightbox-img" src={rawPathUrl(cur.path)} alt={cur.name} />
            <div className="lightbox-bar">
              <button className="nav-btn" disabled={idx === 0} onClick={() => setIdx(idx - 1)}>
                ← 上一张
              </button>
              <span className="lightbox-pos">{idx + 1} / {flat.length}</span>
              <button
                className="nav-btn"
                disabled={idx === flat.length - 1}
                onClick={() => setIdx(idx + 1)}
              >
                下一张 →
              </button>
            </div>
          </div>
        </div>
      )}
    </main>
  )
}

export default Photos
