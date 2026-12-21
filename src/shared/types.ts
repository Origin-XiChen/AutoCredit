export type AppId = 'trae' | 'qoder' | 'qoder-cn' | 'workbuddy' | 'minimax' | 'doubao'

export type ThemeMode = 'system' | 'light' | 'dark'

export type RunStatus =
  | 'idle'
  | 'running'
  | 'success'
  | 'already'
  | 'failed'
  | 'cancelled'
  | 'needs-auth'
  | 'needs-setup'
  | 'unavailable'
  | 'inactive'

export type LogLevel = 'info' | 'success' | 'warn' | 'error'

export interface AppConfig {
  enabled: boolean
  useCustomTime: boolean
  time: string
  /** 开机启动后立即签到一次，忽略设定时间。 */
  bootCheckin: boolean
  /** 自定义登录态 / 数据路径，留空时自动检测。 */
  customPath?: string
  /** 自定义客户端可执行文件或安装目录，留空时自动检测。 */
  customExePath?: string
}

export interface AppRuntime {
  status: RunStatus
  message: string
  credits?: number
  lastSuccessDate?: string
  lastSuccessAt?: string
  lastAttemptAt?: string
  lastAttemptDate?: string
  attempts: number
  todayCheckedIn?: boolean
  probeDate?: string
  userLabel?: string
  updatedAt?: string
  /** 本次启动的开机立即签到尚未触发；主界面显示“开机联网后”。 */
  bootPending?: boolean
  /** 关闭签到时记录的状态基线。 */
  disabledBaselineStatus?: RunStatus
  disabledBaselineMessage?: string
  /** 关闭期间检测到的不同状态。 */
  disabledChangeStatus?: RunStatus
  disabledChangeMessage?: string
  disabledChangeAt?: string
}

export interface GlobalSettings {
  masterEnabled: boolean
  defaultTime: string
  autoLaunch: boolean
  startMinimized: boolean
  closeToTray: boolean
  /** 签到前是否显示右下角倒计时提醒窗口。 */
  showCheckinPopup: boolean
  /** 开机或网络恢复后，若已过签到时间则自动补签。 */
  bootCheckin: boolean
  /** 开机并联网后，所有已启用程序立即签到一次，忽略设定时间。 */
  bootImmediate: boolean
  theme: ThemeMode
  logRetentionDays: number
  developerMode: boolean
  allowPrerelease: boolean
  /** 豆包实验：读取本机登录 Cookie 直接调用接口，不启动/重启客户端。 */
  doubaoSilent: boolean
}

export interface ConfigFile {
  version: number
  settings: GlobalSettings
  apps: Record<AppId, AppConfig>
  runtime: Record<AppId, AppRuntime>
  machineId: string
  createdAt: string
}

export interface AppMeta {
  id: AppId
  name: string
  fullName: string
  description: string
  autoAuth: boolean
  patUrl?: string
  accountHint: string
  note?: string
  /** 每日签到刷新时刻（小时），此时间之前仍属于前一个签到日。 */
  checkinResetHour?: number
}

export interface NetworkStatus {
  online: boolean
  checkedAt?: string
}

export interface BootstrapState {
  /** Tauri 进程内的快照序号；旧版 Electron 不提供。 */
  revision?: number
  settings: GlobalSettings
  apps: Record<AppId, AppConfig>
  runtime: Record<AppId, AppRuntime>
  metas: AppMeta[]
  secrets: Record<AppId, boolean>
  version: string
  dataDir: string
  logsDir: string
  isPackaged: boolean
  network: NetworkStatus
}

export interface LogEntry {
  id: number
  ts: number
  level: LogLevel
  appId?: AppId
  message: string
}

export interface PopupApp {
  id: AppId
  name: string
}

export interface PopupData {
  apps: PopupApp[]
  seconds: number
}

export type PopupTone = 'success' | 'notice' | 'error'

export interface PopupResultItem {
  id: AppId
  name: string
  status: RunStatus
  credits?: number
}

export interface PopupResult {
  tone: PopupTone
  summary: string
  items: PopupResultItem[]
}

export interface PopupPhasePayload {
  phase: 'running' | 'success' | 'notice' | 'error'
  result?: PopupResult
}

/** 需要用户手动处理的程序（登录态失效、配置缺失等）。 */
export interface AttentionApp {
  id: AppId
  name: string
  status: RunStatus
  message: string
}

export interface AttentionData {
  apps: AttentionApp[]
}

export interface DetectResult {
  ok: boolean
  message: string
  userLabel?: string
}

export interface SavePatResult {
  ok: boolean
  message: string
}

export interface LocateResult {
  ok: boolean
  message: string
  dataPath?: string
  exePath?: string
}

/** MiniMax Code 独立 OAuth 授权的当前状态。 */
export interface MinimaxAuthStatus {
  authorized: boolean
  region?: 'cn' | 'global' | null
  expiresAtMs?: number | null
  canRefresh: boolean
}

/** 设备码授权开始后返回的信息。 */
export interface MinimaxAuthStart {
  userCode: string
  verificationUri: string
  verificationUriComplete: string
  expiresIn: number
  interval: number
  region: 'cn' | 'global'
}

export type MinimaxAuthState = 'pending' | 'authorized' | 'denied' | 'expired' | 'error'

export interface MinimaxAuthPollResult {
  state: MinimaxAuthState
  message?: string | null
}


export interface AppInfo {
  version: string
  dataDir: string
  logsDir: string
  isPackaged: boolean
}

export type UpdatePhase =
  | 'checking'
  | 'latest'
  | 'available'
  | 'downloading'
  | 'ready'
  | 'error'
  | 'blocked'

export interface UpdateMirror {
  id: string
  label: string
  url: string
  ok: boolean
  latencyMs: number
  speedKbps: number
  error?: string
}

export interface UpdateStatus {
  phase: UpdatePhase
  message: string
  version?: string
  notes?: string
  progress?: number
}

export interface AutoCreditApi {
  getState(): Promise<BootstrapState>
  onState(callback: (state: BootstrapState) => void): () => void
  onLog(callback: (entry: LogEntry) => void): () => void
  setMaster(enabled: boolean): Promise<BootstrapState | void>
  updateSettings(patch: Partial<GlobalSettings>): Promise<BootstrapState | void>
  updateApp(id: AppId, patch: Partial<AppConfig>): Promise<BootstrapState | void>
  savePat(id: AppId, pat: string): Promise<SavePatResult>
  clearPat(id: AppId): Promise<void>
  minimaxAuthStatus?(): Promise<MinimaxAuthStatus>
  minimaxAuthStart?(): Promise<MinimaxAuthStart>
  minimaxAuthPoll?(): Promise<MinimaxAuthPollResult>
  minimaxAuthCancel?(): Promise<void>
  minimaxAuthClear?(): Promise<void>
  detect(id: AppId): Promise<DetectResult>
  locateApp(id: AppId): Promise<LocateResult>
  pickPath(kind: 'file' | 'directory'): Promise<string | null>
  probeAll(): Promise<void>
  runNow(ids?: AppId[]): Promise<void>
  checkUpdates(): Promise<void>
  testUpdateMirrors?(): Promise<UpdateMirror[]>
  downloadUpdate?(mirrorId: string): Promise<void>
  fetchReleaseNotes?(version: string): Promise<string>
  onUpdateStatus(callback: (status: UpdateStatus) => void): () => void
  onOpenSettingsAbout(callback: () => void): () => void
  installUpdate(): Promise<void>
  getLogs(): Promise<LogEntry[]>
  clearLogs(): Promise<void>
  exportLogs(): Promise<string | null>
  getPopupData(): Promise<PopupData | null>
  onPopupUpdate?(callback: (data: PopupData) => void): () => void
  onPopupDismiss(callback: () => void): () => void
  onPopupPhase?(callback: (payload: PopupPhasePayload) => void): () => void
  popupCancel(): void
  getAttentionData?(): Promise<AttentionData | null>
  onAttentionUpdate?(callback: (data: AttentionData) => void): () => void
  attentionDismiss?(): Promise<void>
  attentionOpen?(id: AppId): Promise<void>
  onAttentionFocus?(callback: (payload: { appId: AppId }) => void): () => void
  answerDoubaoRestart?(accept: boolean): void
  openExternal(url: string): Promise<void>
  openPath(path: string): Promise<void>
  windowMinimize(): void
  windowMaximize(): void
  windowClose(): void
}
