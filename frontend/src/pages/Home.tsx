import { useEffect, useState } from 'react'
import { Link } from 'react-router-dom'
import { apiBase } from '../lib/api'
import '../App.css'

type Health = { name: string; status: string; version: string }

function Home() {
  const [health, setHealth] = useState<Health | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    fetch(`${apiBase}api/health`)
      .then((r) => {
        if (!r.ok) throw new Error(`HTTP ${r.status}`)
        return r.json()
      })
      .then(setHealth)
      .catch((e) => setError(String(e)))
  }, [])

  const connected = health && !error

  return (
    <main className="den">
      <h1 className="den-title">Den</h1>
      <p className="den-sub">你的私人 NAS 小窝</p>
      <div className={`den-status ${connected ? 'on' : 'off'}`}>
        {error ? '后端未连接' : connected ? `后端已连接 · v${health.version}` : '连接中…'}
      </div>
      <section className="den-modules">
        <div className="den-module">🎬 影视库<span>规划中</span></div>
        <div className="den-module">🖼️ 相册<span>规划中</span></div>
        <Link to="/files" className="den-module den-module-ready">
          📁 文件<span>浏览 NAS 数据 →</span>
        </Link>
      </section>
    </main>
  )
}

export default Home
