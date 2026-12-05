import type { AppId, DetectResult, LocateResult } from '@shared/types'
import type { Adapter, Outcome, ProbeResult, Readiness } from './types'

/** Electron 版本仅为历史兼容保留，MiniMax Code 签到只在 Tauri 版本中提供。 */
const MESSAGE = 'MiniMax Code 签到仅在 Tauri 版本中提供，请使用最新安装包'

export class MinimaxAdapter implements Adapter {
  readonly id: AppId = 'minimax'

  readiness(): Readiness {
    return { ready: false, message: MESSAGE, status: 'needs-setup' }
  }

  async detect(): Promise<DetectResult> {
    return { ok: false, message: MESSAGE }
  }

  async probe(): Promise<ProbeResult> {
    return { checkedIn: false, status: 'needs-setup', message: MESSAGE }
  }

  async checkIn(): Promise<Outcome> {
    return { status: 'needs-setup', message: MESSAGE }
  }

  locate(): LocateResult {
    return { ok: false, message: MESSAGE }
  }
}
