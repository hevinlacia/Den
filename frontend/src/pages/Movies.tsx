import { useEffect, useMemo, useState } from 'react'
import { Link } from 'react-router-dom'
import { type Movie, type MoviesResponse, formatSize, formatTime, listMovies, rawPathUrl } from '../lib/api'
import '../App.css'

function Movies() {
  const [data, setData] = useState<MoviesResponse | null>(null)
  const [error, setError] = useState('')
  const [playing, setPlaying] = useState<Movie | null>(null)

  useEffect(() => {
    let cancelled = false
    listMovies()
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

  // 按 parent 目录分组（保持后端排序：目录名 + 文件名）
  const groups = useMemo(() => {
    const map = new Map<string, Movie[]>()
    for (const m of data?.movies ?? []) {
      const list = map.get(m.parent) ?? []
      list.push(m)
      map.set(m.parent, list)
    }
    return [...map.entries()]
  }, [data])

  // Esc 关闭播放器
  useEffect(() => {
    if (!playing) return
    const onKey = (e: KeyboardEvent) => {
      if (e.key === 'Escape') setPlaying(null)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [playing])

  return (
    <main className="movies">
      <header className="movies-head">
        <Link to="/" className="files-back">← 首页</Link>
        <h1 className="movies-title">🎬 影视库</h1>
        <span className="movies-count">
          {data ? `${data.movies.length} 部${data.truncated ? '（已达扫描上限）' : ''}` : ''}
        </span>
      </header>

      {error && <p className="files-hint files-error">{error}</p>}
      {!error && !data && <p className="files-hint">扫描中…</p>}
      {data && data.movies.length === 0 && (
        <div className="movies-empty">
          <p>库目录「{data.root}」里还没有视频文件。</p>
          <p className="movies-empty-sub">
            把视频放进 NAS 的「{data.root}」目录即可（支持 mp4/mkv/avi/mov/webm 等）；
            可用环境变量 DEN_MOVIES_DIR 更换库目录。
          </p>
        </div>
      )}

      {groups.map(([parent, movies]) => (
        <section key={parent} className="movies-group">
          <h2 className="movies-group-name">{parent || data?.root || '影视库'}</h2>
          <ul className="files-list">
            {movies.map((m) => (
              <li key={m.path} className="file-row">
                <button className="file-name movie-name" onClick={() => setPlaying(m)}>
                  🎬 {m.name}
                </button>
                <span className="file-size">{formatSize(m.size)}</span>
                <span className="file-time">{formatTime(m.modified)}</span>
              </li>
            ))}
          </ul>
        </section>
      ))}

      {playing && (
        <div className="player-mask" onClick={() => setPlaying(null)}>
          <div className="player-card" onClick={(e) => e.stopPropagation()}>
            <header className="player-head">
              <span className="player-title" title={playing.path}>🎬 {playing.name}</span>
              <span className="preview-actions">
                <span className="player-path">{playing.parent || data?.root}</span>
                <button onClick={() => setPlaying(null)}>✕</button>
              </span>
            </header>
            <video
              className="player-video"
              src={rawPathUrl(playing.path)}
              controls
              autoPlay
              preload="metadata"
            />
            <p className="player-hint">浏览器不支持的封装格式（如部分 mkv/avi/rmvb）可能无法播放，Esc 或 ✕ 退出</p>
          </div>
        </div>
      )}
    </main>
  )
}

export default Movies
