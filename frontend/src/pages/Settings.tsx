import { useEffect, useState } from 'react'
import { Link } from 'react-router-dom'
import {
  type MountsResponse,
  type NfsExport,
  type NfsExportInput,
  type NfsListResponse,
  type RemoteMount,
  type RemoteMountInput,
  type SmbListResponse,
  type SmbShare,
  type SmbShareInput,
  createMount,
  createNfsExport,
  createSmbShare,
  deleteMount,
  deleteNfsExport,
  deleteSmbShare,
  deleteSmbUser,
  listMounts,
  listNfsExports,
  listSmbShares,
  mountOne,
  setSmbUser,
  unmountOne,
  updateMount,
  updateNfsExport,
  updateSmbShare,
} from '../lib/api'
import '../App.css'

type Tab = 'smb' | 'nfs' | 'mounts'

type SmbForm = {
  original: string | null
  name: string
  path: string
  read_only: boolean
  guest_ok: boolean
  valid_users: string
  comment: string
}

type NfsForm = {
  original: string | null
  name: string
  path: string
  clients: string
  read_only: boolean
  root_squash: boolean
}

type MountForm = {
  original: string | null
  name: string
  protocol: 'smb' | 'nfs'
  has_password: boolean
  host: string
  remote_path: string
  username: string
  password: string
  read_only: boolean
}

function ServiceBadge({ name, state }: { name: string; state: string }) {
  const cls = state === 'active' ? 'badge ok' : state === 'unknown' ? 'badge' : 'badge off'
  return (
    <span className={cls}>
      {name}：{state}
    </span>
  )
}

function splitUsers(text: string): string[] {
  return text
    .split(/[,，\s]+/)
    .map((s) => s.trim())
    .filter(Boolean)
}

function Settings() {
  const [tab, setTab] = useState<Tab>('smb')
  const [smb, setSmb] = useState<SmbListResponse | null>(null)
  const [nfs, setNfs] = useState<NfsListResponse | null>(null)
  const [mounts, setMounts] = useState<MountsResponse | null>(null)
  const [loading, setLoading] = useState(true)
  const [error, setError] = useState('')
  const [actionError, setActionError] = useState('')
  const [notice, setNotice] = useState('')

  const [smbForm, setSmbForm] = useState<SmbForm | null>(null)
  const [nfsForm, setNfsForm] = useState<NfsForm | null>(null)
  const [mountForm, setMountForm] = useState<MountForm | null>(null)
  const [userName, setUserName] = useState('')
  const [userPass, setUserPass] = useState('')

  useEffect(() => {
    let cancelled = false
    Promise.all([listSmbShares(), listNfsExports(), listMounts()])
      .then(([a, b, c]) => {
        if (cancelled) return
        setSmb(a)
        setNfs(b)
        setMounts(c)
      })
      .catch((e: Error) => {
        if (!cancelled) setError(e.message)
      })
      .finally(() => {
        if (!cancelled) setLoading(false)
      })
    return () => {
      cancelled = true
    }
  }, [])

  const refreshAll = () => {
    void listSmbShares()
      .then(setSmb)
      .catch((e: Error) => setError(e.message))
    void listNfsExports()
      .then(setNfs)
      .catch((e: Error) => setError(e.message))
    void listMounts()
      .then(setMounts)
      .catch((e: Error) => setError(e.message))
  }

  const act = (fn: () => Promise<unknown>, okMsg: string, onOk?: () => void) => {
    setActionError('')
    setNotice('')
    void fn()
      .then(() => {
        setNotice(okMsg)
        onOk?.()
      })
      .catch((e: Error) => {
        setActionError(e.message)
      })
      .finally(refreshAll)
  }

  const formError = actionError ? <p className="files-error settings-form-error">{actionError}</p> : null

  // ---- SMB 共享 ----
  const openSmbForm = (share?: SmbShare) => {
    setActionError('')
    if (share) {
      setSmbForm({
        original: share.name,
        name: share.name,
        path: share.path,
        read_only: share.read_only,
        guest_ok: share.guest_ok,
        valid_users: share.valid_users.join(', '),
        comment: share.comment,
      })
    } else {
      setSmbForm({
        original: null,
        name: '',
        path: '',
        read_only: false,
        guest_ok: false,
        valid_users: '',
        comment: '',
      })
    }
  }

  const saveSmb = () => {
    if (!smbForm) return
    const name = smbForm.name.trim()
    if (!name) {
      setActionError('请填写共享名')
      return
    }
    const input: SmbShareInput = {
      path: smbForm.path.trim(),
      read_only: smbForm.read_only,
      guest_ok: smbForm.guest_ok,
      valid_users: splitUsers(smbForm.valid_users),
      comment: smbForm.comment.trim(),
    }
    const original = smbForm.original
    if (original) {
      act(() => updateSmbShare(original, input), `已更新共享 ${original}`, () => setSmbForm(null))
    } else {
      act(() => createSmbShare({ ...input, name }), `已创建共享 ${name}`, () => setSmbForm(null))
    }
  }

  const removeSmb = (name: string) => {
    if (!window.confirm(`确定删除 SMB 共享「${name}」吗？`)) return
    act(() => deleteSmbShare(name), `已删除共享 ${name}`)
  }

  const saveUser = () => {
    const u = userName.trim()
    if (!u || !userPass) {
      setActionError('请填写用户名和密码')
      return
    }
    act(
      () => setSmbUser(u, userPass),
      `已设置 SMB 用户 ${u}`,
      () => {
        setUserName('')
        setUserPass('')
      },
    )
  }

  const removeUser = (name: string) => {
    if (!window.confirm(`确定删除 SMB 用户「${name}」吗？`)) return
    act(() => deleteSmbUser(name), `已删除 SMB 用户 ${name}`)
  }

  // ---- NFS 导出 ----
  const openNfsForm = (exp?: NfsExport) => {
    setActionError('')
    if (exp) {
      setNfsForm({
        original: exp.name,
        name: exp.name,
        path: exp.path,
        clients: exp.clients,
        read_only: exp.read_only,
        root_squash: exp.root_squash,
      })
    } else {
      setNfsForm({
        original: null,
        name: '',
        path: '',
        clients: '192.168.6.0/24',
        read_only: false,
        root_squash: true,
      })
    }
  }

  const saveNfs = () => {
    if (!nfsForm) return
    const name = nfsForm.name.trim()
    if (!name) {
      setActionError('请填写导出名')
      return
    }
    const input: NfsExportInput = {
      path: nfsForm.path.trim(),
      clients: nfsForm.clients.trim(),
      read_only: nfsForm.read_only,
      root_squash: nfsForm.root_squash,
    }
    const original = nfsForm.original
    if (original) {
      act(() => updateNfsExport(original, input), `已更新导出 ${original}`, () => setNfsForm(null))
    } else {
      act(() => createNfsExport({ ...input, name }), `已创建导出 ${name}`, () => setNfsForm(null))
    }
  }

  const removeNfs = (name: string) => {
    if (!window.confirm(`确定删除 NFS 导出「${name}」吗？`)) return
    act(() => deleteNfsExport(name), `已删除导出 ${name}`)
  }

  // ---- 远程挂载 ----
  const openMountForm = (m?: RemoteMount) => {
    setActionError('')
    if (m) {
      setMountForm({
        original: m.name,
        name: m.name,
        protocol: m.protocol,
        has_password: m.has_password,
        host: m.host,
        remote_path: m.remote_path,
        username: m.username,
        password: '',
        read_only: m.read_only,
      })
    } else {
      setMountForm({
        original: null,
        name: '',
        protocol: 'smb',
        has_password: false,
        host: '',
        remote_path: '',
        username: '',
        password: '',
        read_only: false,
      })
    }
  }

  const saveMount = () => {
    if (!mountForm) return
    const name = mountForm.name.trim()
    if (!name) {
      setActionError('请填写挂载名')
      return
    }
    const input: RemoteMountInput = {
      protocol: mountForm.protocol,
      host: mountForm.host.trim(),
      remote_path: mountForm.remote_path.trim(),
      read_only: mountForm.read_only,
    }
    if (mountForm.protocol === 'smb') {
      input.username = mountForm.username.trim()
      if (mountForm.password !== '') input.password = mountForm.password
    }
    const original = mountForm.original
    if (original) {
      act(() => updateMount(original, input), `已更新挂载 ${original}`, () => setMountForm(null))
    } else {
      act(() => createMount({ ...input, name }), `已挂载 ${name}`, () => setMountForm(null))
    }
  }

  const toggleMount = (m: RemoteMount) => {
    if (m.mounted) {
      act(() => unmountOne(m.name), `已卸载 ${m.name}`)
    } else {
      act(() => mountOne(m.name), `已挂载 ${m.name}`)
    }
  }

  const removeMount = (name: string) => {
    if (!window.confirm(`确定删除远程挂载「${name}」吗？（会先卸载）`)) return
    act(() => deleteMount(name), `已删除挂载 ${name}`)
  }

  const smbServices = smb?.services
  const nfsServices = nfs?.services
  const mountBase = mounts?.base ?? '网络挂载'

  return (
    <main className="settings">
      <header className="settings-head">
        <Link to="/" className="files-back">
          ← 首页
        </Link>
        <h1 className="settings-title">设置 · 网络共享</h1>
      </header>

      <nav className="settings-tabs">
        <button className={`settings-tab ${tab === 'smb' ? 'active' : ''}`} onClick={() => setTab('smb')}>
          SMB 共享
        </button>
        <button className={`settings-tab ${tab === 'nfs' ? 'active' : ''}`} onClick={() => setTab('nfs')}>
          NFS 导出
        </button>
        <button className={`settings-tab ${tab === 'mounts' ? 'active' : ''}`} onClick={() => setTab('mounts')}>
          远程挂载
        </button>
      </nav>

      {notice && <p className="settings-notice">{notice}</p>}
      {actionError && !smbForm && !nfsForm && !mountForm && (
        <p className="files-error settings-banner">{actionError}</p>
      )}
      {error && <p className="files-error settings-banner">{error}</p>}
      {loading && <p className="files-hint">加载中…</p>}

      {!loading && tab === 'smb' && (
        <section className="settings-panel">
          <div className="settings-section-head">
            <h2 className="settings-section-title">SMB 共享</h2>
            {smbServices && (
              <>
                <ServiceBadge name="smbd" state={smbServices.smbd} />
                <ServiceBadge name="nmbd" state={smbServices.nmbd} />
              </>
            )}
            <span className="settings-spacer" />
            <button className="btn btn-primary" onClick={() => openSmbForm()}>
              新增共享
            </button>
          </div>
          <p className="settings-hint">
            共享路径相对数据目录（留空 = 数据根目录）；写入时固定使用 force user=root 以匹配 NAS 文件权限。
          </p>

          {smb?.shares.length === 0 && <p className="files-hint">暂无 SMB 共享</p>}
          {smb?.shares.map((s) => (
            <article key={s.name} className="settings-card">
              <div className="settings-card-head">
                <span className="settings-card-title">[{s.name}]</span>
                <span className="badge">{s.read_only ? '只读' : '读写'}</span>
                {s.guest_ok && <span className="badge warn">允许访客</span>}
                {s.valid_users.length > 0 && (
                  <span className="badge">用户：{s.valid_users.join(', ')}</span>
                )}
                <span className="settings-actions">
                  <button className="btn" onClick={() => openSmbForm(s)}>
                    编辑
                  </button>
                  <button className="btn btn-danger" onClick={() => removeSmb(s.name)}>
                    删除
                  </button>
                </span>
              </div>
              <div className="settings-card-body">
                <span>路径：{s.path || '（数据根目录）'}</span>
                {s.comment && <span>备注：{s.comment}</span>}
              </div>
            </article>
          ))}

          <div className="settings-section-head">
            <h2 className="settings-section-title">SMB 用户</h2>
          </div>
          <p className="settings-hint">
            新增用户会创建同名本地账号（nologin）并设置 Samba 密码；已有账号仅更新密码。
          </p>
          <div className="settings-card">
            <div className="settings-row">
              <input
                className="settings-inline-input"
                placeholder="用户名（小写字母/数字/_/-）"
                value={userName}
                onChange={(e) => setUserName(e.target.value)}
              />
              <input
                className="settings-inline-input"
                type="password"
                placeholder="密码（≥6 位）"
                value={userPass}
                onChange={(e) => setUserPass(e.target.value)}
                onKeyDown={(e) => {
                  if (e.key === 'Enter') saveUser()
                }}
              />
              <button className="btn btn-primary" onClick={saveUser}>
                添加 / 改密
              </button>
            </div>
            {smb && smb.users.length > 0 ? (
              <ul className="settings-user-list">
                {smb.users.map((u) => (
                  <li key={u.name} className="settings-user-row">
                    <span>👤 {u.name}</span>
                    {!u.unix && <span className="badge warn">无本地账号</span>}
                    <span className="settings-spacer" />
                    <button className="btn btn-danger" onClick={() => removeUser(u.name)}>
                      删除
                    </button>
                  </li>
                ))}
              </ul>
            ) : (
              <p className="settings-hint">暂无 SMB 用户</p>
            )}
          </div>
        </section>
      )}

      {!loading && tab === 'nfs' && (
        <section className="settings-panel">
          <div className="settings-section-head">
            <h2 className="settings-section-title">NFS 导出</h2>
            {nfsServices && (
              <>
                <ServiceBadge name="nfs-ganesha" state={nfsServices.nfs_ganesha} />
                <ServiceBadge name="rpcbind" state={nfsServices.rpcbind} />
              </>
            )}
            <span className="settings-spacer" />
            <button className="btn btn-primary" onClick={() => openNfsForm()}>
              新增导出
            </button>
          </div>
          <p className="settings-hint">
            客户端挂载：<code>mount -t nfs &lt;NAS地址&gt;:/&lt;导出名&gt; /mnt/xxx</code>；客户端填写
            IP/CIDR，多个用逗号分隔，<code>*</code> 表示不限制。修改后自动重载 nfs-ganesha。
          </p>

          {nfs?.exports.length === 0 && <p className="files-hint">暂无 NFS 导出</p>}
          {nfs?.exports.map((e) => (
            <article key={e.name} className="settings-card">
              <div className="settings-card-head">
                <span className="settings-card-title">/{e.name}</span>
                <span className="badge">{e.read_only ? '只读' : '读写'}</span>
                <span className="badge">{e.root_squash ? 'root_squash' : 'no_root_squash'}</span>
                <span className="settings-actions">
                  <button className="btn" onClick={() => openNfsForm(e)}>
                    编辑
                  </button>
                  <button className="btn btn-danger" onClick={() => removeNfs(e.name)}>
                    删除
                  </button>
                </span>
              </div>
              <div className="settings-card-body">
                <span>路径：{e.path || '（数据根目录）'}</span>
                <span>客户端：{e.clients}</span>
              </div>
            </article>
          ))}
        </section>
      )}

      {!loading && tab === 'mounts' && (
        <section className="settings-panel">
          <div className="settings-section-head">
            <h2 className="settings-section-title">远程挂载</h2>
            <span className="settings-spacer" />
            <button className="btn btn-primary" onClick={() => openMountForm()}>
              新增挂载
            </button>
          </div>
          <p className="settings-hint">
            把远程 SMB/NFS 共享挂到「文件」的 <code>{mountBase}/&lt;名称&gt;</code>
            下；Den 重启时会自动重挂。
          </p>

          {mounts?.mounts.length === 0 && <p className="files-hint">暂无远程挂载</p>}
          {mounts?.mounts.map((m) => (
            <article key={m.name} className="settings-card">
              <div className="settings-card-head">
                <span className="settings-card-title">{m.name}</span>
                <span className="badge">{m.protocol.toUpperCase()}</span>
                <span className={`badge ${m.mounted ? 'ok' : 'off'}`}>
                  {m.mounted ? '已挂载' : '未挂载'}
                </span>
                {m.read_only && <span className="badge">只读</span>}
                <span className="settings-actions">
                  <button className="btn" onClick={() => toggleMount(m)}>
                    {m.mounted ? '卸载' : '挂载'}
                  </button>
                  <button className="btn" onClick={() => openMountForm(m)}>
                    编辑
                  </button>
                  <button className="btn btn-danger" onClick={() => removeMount(m.name)}>
                    删除
                  </button>
                </span>
              </div>
              <div className="settings-card-body">
                <span>
                  远程地址：{m.protocol === 'smb' ? `//${m.host}/${m.remote_path}` : `${m.host}:${m.remote_path}`}
                </span>
                {m.protocol === 'smb' && (
                  <span>账号：{m.username || '访客'}{m.has_password ? '（已保存密码）' : ''}</span>
                )}
                <span>
                  挂载点：{m.mount_point}{' '}
                  {m.mounted && (
                    <Link className="settings-link" to={`/files?path=${encodeURIComponent(m.mount_point)}`}>
                      打开文件
                    </Link>
                  )}
                </span>
              </div>
            </article>
          ))}
        </section>
      )}

      {smbForm && (
        <div className="modal-mask" onClick={() => setSmbForm(null)}>
          <div className="settings-modal" onClick={(e) => e.stopPropagation()}>
            <h3 className="modal-title">{smbForm.original ? `编辑共享「${smbForm.original}」` : '新增 SMB 共享'}</h3>
            <div className="settings-field">
              <label>共享名</label>
              <input
                value={smbForm.name}
                disabled={Boolean(smbForm.original)}
                placeholder="如 nas_data"
                onChange={(e) => setSmbForm({ ...smbForm, name: e.target.value })}
              />
            </div>
            <div className="settings-field">
              <label>路径（相对数据目录，留空 = 数据根目录）</label>
              <input
                value={smbForm.path}
                placeholder="如 图片 或 文档/资料"
                onChange={(e) => setSmbForm({ ...smbForm, path: e.target.value })}
              />
            </div>
            <div className="settings-field">
              <label>允许的用户（逗号分隔，留空 = 不限）</label>
              <input
                value={smbForm.valid_users}
                placeholder="如 nas, bob"
                onChange={(e) => setSmbForm({ ...smbForm, valid_users: e.target.value })}
              />
            </div>
            <div className="settings-field">
              <label>备注</label>
              <input
                value={smbForm.comment}
                placeholder="可选"
                onChange={(e) => setSmbForm({ ...smbForm, comment: e.target.value })}
              />
            </div>
            <label className="settings-check">
              <input
                type="checkbox"
                checked={smbForm.read_only}
                onChange={(e) => setSmbForm({ ...smbForm, read_only: e.target.checked })}
              />
              只读共享
            </label>
            <label className="settings-check">
              <input
                type="checkbox"
                checked={smbForm.guest_ok}
                onChange={(e) => setSmbForm({ ...smbForm, guest_ok: e.target.checked })}
              />
              允许访客访问
            </label>
            {formError}
            <div className="modal-actions">
              <button className="btn" onClick={() => setSmbForm(null)}>
                取消
              </button>
              <button className="btn btn-primary" onClick={saveSmb}>
                保存
              </button>
            </div>
          </div>
        </div>
      )}

      {nfsForm && (
        <div className="modal-mask" onClick={() => setNfsForm(null)}>
          <div className="settings-modal" onClick={(e) => e.stopPropagation()}>
            <h3 className="modal-title">{nfsForm.original ? `编辑导出「/${nfsForm.original}」` : '新增 NFS 导出'}</h3>
            <div className="settings-field">
              <label>导出名（即 NFSv4 pseudo 路径 /&lt;名称&gt;）</label>
              <input
                value={nfsForm.name}
                disabled={Boolean(nfsForm.original)}
                placeholder="如 nas_data"
                onChange={(e) => setNfsForm({ ...nfsForm, name: e.target.value })}
              />
            </div>
            <div className="settings-field">
              <label>路径（相对数据目录，留空 = 数据根目录）</label>
              <input
                value={nfsForm.path}
                placeholder="如 影视"
                onChange={(e) => setNfsForm({ ...nfsForm, path: e.target.value })}
              />
            </div>
            <div className="settings-field">
              <label>允许的客户端（IP/CIDR，逗号分隔；* 表示不限制）</label>
              <input
                value={nfsForm.clients}
                placeholder="192.168.6.0/24"
                onChange={(e) => setNfsForm({ ...nfsForm, clients: e.target.value })}
              />
            </div>
            <label className="settings-check">
              <input
                type="checkbox"
                checked={nfsForm.read_only}
                onChange={(e) => setNfsForm({ ...nfsForm, read_only: e.target.checked })}
              />
              只读导出
            </label>
            <label className="settings-check">
              <input
                type="checkbox"
                checked={nfsForm.root_squash}
                onChange={(e) => setNfsForm({ ...nfsForm, root_squash: e.target.checked })}
              />
              root_squash（客户端 root 映射为匿名用户，更安全）
            </label>
            {formError}
            <div className="modal-actions">
              <button className="btn" onClick={() => setNfsForm(null)}>
                取消
              </button>
              <button className="btn btn-primary" onClick={saveNfs}>
                保存
              </button>
            </div>
          </div>
        </div>
      )}

      {mountForm && (
        <div className="modal-mask" onClick={() => setMountForm(null)}>
          <div className="settings-modal" onClick={(e) => e.stopPropagation()}>
            <h3 className="modal-title">{mountForm.original ? `编辑挂载「${mountForm.original}」` : '新增远程挂载'}</h3>
            <div className="settings-field">
              <label>挂载名</label>
              <input
                value={mountForm.name}
                disabled={Boolean(mountForm.original)}
                placeholder="如 office_nas"
                onChange={(e) => setMountForm({ ...mountForm, name: e.target.value })}
              />
            </div>
            <div className="settings-field">
              <label>协议</label>
              <select
                value={mountForm.protocol}
                onChange={(e) =>
                  setMountForm({ ...mountForm, protocol: e.target.value as 'smb' | 'nfs' })
                }
              >
                <option value="smb">SMB / CIFS</option>
                <option value="nfs">NFS</option>
              </select>
            </div>
            <div className="settings-field">
              <label>主机地址</label>
              <input
                value={mountForm.host}
                placeholder="如 192.168.6.10 或 nas.local"
                onChange={(e) => setMountForm({ ...mountForm, host: e.target.value })}
              />
            </div>
            <div className="settings-field">
              <label>{mountForm.protocol === 'smb' ? '共享名' : 'NFS 导出路径'}</label>
              <input
                value={mountForm.remote_path}
                placeholder={mountForm.protocol === 'smb' ? '如 nas_data' : '如 /nas_data'}
                onChange={(e) => setMountForm({ ...mountForm, remote_path: e.target.value })}
              />
            </div>
            {mountForm.protocol === 'smb' && (
              <>
                <div className="settings-field">
                  <label>用户名（留空 = 访客挂载）</label>
                  <input
                    value={mountForm.username}
                    placeholder="如 nas"
                    onChange={(e) => setMountForm({ ...mountForm, username: e.target.value })}
                  />
                </div>
                <div className="settings-field">
                  <label>密码</label>
                  <input
                    type="password"
                    value={mountForm.password}
                    placeholder={
                      mountForm.original && mountForm.has_password ? '留空保持不变' : '可留空'
                    }
                    onChange={(e) => setMountForm({ ...mountForm, password: e.target.value })}
                  />
                </div>
              </>
            )}
            <label className="settings-check">
              <input
                type="checkbox"
                checked={mountForm.read_only}
                onChange={(e) => setMountForm({ ...mountForm, read_only: e.target.checked })}
              />
              只读挂载
            </label>
            {formError}
            <div className="modal-actions">
              <button className="btn" onClick={() => setMountForm(null)}>
                取消
              </button>
              <button className="btn btn-primary" onClick={saveMount}>
                保存并挂载
              </button>
            </div>
          </div>
        </div>
      )}
    </main>
  )
}

export default Settings
