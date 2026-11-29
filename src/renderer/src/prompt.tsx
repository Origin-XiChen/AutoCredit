import { StrictMode, useEffect, useState } from 'react'
import { createRoot } from 'react-dom/client'
import { installTauriApi } from './tauri-api'
import './prompt.css'

installTauriApi()

const TIMEOUT_SECONDS = 20

function PromptApp() {
  const [seconds, setSeconds] = useState(TIMEOUT_SECONDS)
  const [answered, setAnswered] = useState(false)

  useEffect(() => {
    const timer = setInterval(() => {
      setSeconds((value) => (value > 0 ? value - 1 : 0))
    }, 1000)
    return () => clearInterval(timer)
  }, [])

  useEffect(() => {
    if (seconds !== 0 || answered) return
    setAnswered(true)
    window.autoCredit.answerDoubaoRestart?.(false)
  }, [seconds, answered])

  const answer = (accept: boolean): void => {
    if (answered) return
    setAnswered(true)
    window.autoCredit.answerDoubaoRestart?.(accept)
  }

  return (
    <div className="prompt-card">
      <div className="prompt-mark">豆</div>
      <div className="prompt-content">
        <h1>豆包需要重启才能签到</h1>
        <p>检测到豆包正在运行。签到需要关闭并重新打开豆包，未发送的内容可能丢失。</p>
        <div className="prompt-progress">
          <span style={{ width: `${(seconds / TIMEOUT_SECONDS) * 100}%` }} />
        </div>
        <div className="prompt-footer">
          <span>{answered ? '正在处理…' : `${seconds} 秒内未选择将跳过豆包签到`}</span>
          <div className="prompt-actions">
            <button className="prompt-btn ghost" onClick={() => answer(false)} disabled={answered}>
              跳过豆包
            </button>
            <button className="prompt-btn primary" onClick={() => answer(true)} disabled={answered}>
              重启并签到
            </button>
          </div>
        </div>
      </div>
    </div>
  )
}

createRoot(document.getElementById('root') as HTMLElement).render(
  <StrictMode>
    <PromptApp />
  </StrictMode>,
)
