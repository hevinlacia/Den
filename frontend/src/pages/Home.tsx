import { useEffect, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { apiBase } from '../lib/api'
import '../App.css'

type Health = { name: string; status: string; version: string }

type AppDef = {
  id: string
  icon: string
  name: string
  desc: string
  ready: boolean
  path?: string
  /** 图标底色渐变 */
  tone: string
}

const APPS: AppDef[] = [
  { id: 'files', icon: '📁', name: '文件', desc: '浏览 NAS 数据', ready: true, path: '/files', tone: 'linear-gradient(135deg, #f7d774, #e8a33d)' },
  { id: 'movies', icon: '🎬', name: '影视', desc: '在线播放', ready: true, path: '/movies', tone: 'linear-gradient(135deg, #6f7dd6, #48509e)' },
  { id: 'photos', icon: '🖼️', name: '相册', desc: '浏览 NAS 照片', ready: true, path: '/photos', tone: 'linear-gradient(135deg, #64b5f6, #3d7dd6)' },
  { id: 'settings', icon: '⚙️', name: '设置', desc: 'SMB 与远程挂载', ready: true, path: '/settings', tone: 'linear-gradient(135deg, #9aa4b2, #4a5568)' },
]

function Home() {
  const navigate = useNavigate()
  const [health, setHealth] = useState<Health | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [now, setNow] = useState(() => new Date())
  const [selected, setSelected] = useState<string | null>(null)
  const [toast, setToast] = useState<string | null>(null)

  useEffect(() => {
    fetch(`${apiBase}api/health`)
      .then((r) => {
        if (!r.ok) throw new Error(`HTTP ${r.status}`)
        return r.json()
      })
      .then(setHealth)
      .catch((e) => setError(String(e)))
  }, [])

  // 顶部时钟每 30s 刷新
  useEffect(() => {
    const t = setInterval(() => setNow(new Date()), 30_000)
    return () => clearInterval(t)
  }, [])

  const showToast = (msg: string) => {
    setToast(msg)
    window.setTimeout(() => setToast(null), 2400)
  }

  const openApp = (app: AppDef) => {
    if (app.ready && app.path) {
      navigate(app.path)
    } else {
      showToast(`${app.icon} ${app.name} · ${app.desc}，敬请期待`)
    }
  }

  const time = now.toLocaleTimeString('zh-CN', { hour: '2-digit', minute: '2-digit', hour12: false })
  const date = now.toLocaleDateString('zh-CN', { month: 'long', day: 'numeric', weekday: 'short' })
  const connected = health && !error

  return (
    <div
      className="desktop"
      onClick={() => setSelected(null)}
      onDoubleClick={(e) => {
        // 双击桌面空白处无动作，避免误触；仅在图标上处理打开
        e.preventDefault()
      }}
    >
      <header className="status-bar">
        <span className="status-brand">🏠 Den</span>
        <span className="status-spacer" />
        <span className={`status-dot ${connected ? 'on' : error ? 'off' : 'pending'}`} />
        <span className="status-text">
          {error ? '后端未连接' : connected ? `已连接 · v${health.version}` : '连接中…'}
        </span>
        <span className="status-clock" title={date}>
          {date} {time}
        </span>
      </header>

      <div className="desk-icons">
        {APPS.map((app) => (
          <button
            key={app.id}
            className={`desk-icon ${selected === app.id ? 'selected' : ''} ${app.ready ? '' : 'planned'}`}
            onClick={(e) => {
              e.stopPropagation()
              setSelected(app.id)
            }}
            onDoubleClick={(e) => {
              e.stopPropagation()
              openApp(app)
            }}
            onKeyDown={(e) => {
              if (e.key === 'Enter') openApp(app)
            }}
          >
            <span className="desk-icon-art" style={{ background: app.tone }}>
              {app.icon}
              {!app.ready && <span className="desk-icon-badge">规划中</span>}
            </span>
            <span className="desk-icon-name">{app.name}</span>
            <span className="desk-icon-desc">{app.desc}</span>
          </button>
        ))}
      </div>

      <p className="desk-hint">单击选中 · 双击打开</p>

      {toast && <div className="desk-toast">{toast}</div>}
    </div>
  )
}

export default Home
