import { StrictMode, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import type { AttentionData } from '@shared/types'
import { installTauriApi } from './tauri-api'
import './attention.css'

installTauriApi()

function AttentionApp() {
  const [data, setData] = useState<AttentionData | null>(null)
  const [closing, setClosing] = useState(false)

  useEffect(() => {
    void window.autoCredit.getAttentionData?.().then((value) => {
      if (value) setData(value)
    })
    const off = window.autoCredit.onAttentionUpdate?.((next) => {
      setData(next)
      setClosing(false)
    })
    return () => off?.()
  }, [])

  const close = (): void => {
    if (closing) return
    setClosing(true)
    window.setTimeout(() => void window.autoCredit.attentionDismiss?.(), 140)
  }

  const open = (id: AttentionData['apps'][number]['id']): void => {
    void window.autoCredit.attentionOpen?.(id)
  }

  if (!data || data.apps.length === 0) return null

  return (
    <div className={`attention-card${closing ? ' closing' : ''}`}>
      <div className="attention-head">
        <span className="attention-mark">!</span>
        <div className="attention-title">
          <h1>需要手动处理</h1>
          <p>以下签到需要重新登录或调整配置，处理后才会恢复自动签到。</p>
        </div>
      </div>

      <ul className="attention-list">
        {data.apps.map((app) => (
          <li key={app.id}>
            <div className="attention-copy">
              <strong>{app.name}</strong>
              <small>{app.message}</small>
            </div>
            <button type="button" className="attention-open" onClick={() => open(app.id)}>
              去处理
            </button>
          </li>
        ))}
      </ul>

      <div className="attention-footer">
        <span>登录态或配置修复后会自动恢复</span>
        <button type="button" className="attention-later" onClick={close}>
          稍后处理
        </button>
      </div>
    </div>
  )
}

createRoot(document.getElementById('root') as HTMLElement).render(
  <StrictMode>
    <AttentionApp />
  </StrictMode>,
)
