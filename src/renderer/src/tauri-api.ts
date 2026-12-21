import { invoke } from '@tauri-apps/api/core'
import { listen } from '@tauri-apps/api/event'
import type {
  AppConfig,
  AppId,
  AttentionData,
  AutoCreditApi,
  BootstrapState,
  DetectResult,
  GlobalSettings,
  LocateResult,
  LogEntry,
  MinimaxAuthPollResult,
  MinimaxAuthStart,
  MinimaxAuthStatus,
  PopupData,
  PopupPhasePayload,
  SavePatResult,
  UpdateMirror,
  UpdateStatus,
} from '@shared/types'

function subscribe<T>(event: string, callback: (payload: T) => void): () => void {
  let disposed = false
  let unlisten: (() => void) | undefined
  void listen<T>(event, (payload) => callback(payload.payload))
    .then((fn) => {
      if (disposed) fn()
      else unlisten = fn
    })
    .catch(() => {})
  return () => {
    disposed = true
    unlisten?.()
    unlisten = undefined
  }
}

/** 在 Tauri 中复用现有的 window.autoCredit 接口，渲染层无需改调用方式。 */
export function installTauriApi(): void {
  if (!('__TAURI_INTERNALS__' in window)) return

  const api: AutoCreditApi = {
    getState: () => invoke<BootstrapState>('state_get'),
    onState: (callback) => subscribe<BootstrapState>('state:update', callback),
    onLog: (callback) => subscribe<LogEntry>('log:new', callback),
    setMaster: (enabled: boolean) => invoke<BootstrapState>('master_set', { enabled }),
    updateSettings: (patch: Partial<GlobalSettings>) => invoke<BootstrapState>('settings_update', { patch }),
    updateApp: (id: AppId, patch: Partial<AppConfig>) => invoke<BootstrapState>('app_update', { id, patch }),
    savePat: (id: AppId, pat: string) => invoke<SavePatResult>('pat_save', { id, pat }),
    clearPat: (id: AppId) => invoke('pat_clear', { id }),
    minimaxAuthStatus: () => invoke<MinimaxAuthStatus>('minimax_auth_status'),
    minimaxAuthStart: () => invoke<MinimaxAuthStart>('minimax_auth_start'),
    minimaxAuthPoll: () => invoke<MinimaxAuthPollResult>('minimax_auth_poll'),
    minimaxAuthCancel: () => invoke('minimax_auth_cancel'),
    minimaxAuthClear: () => invoke('minimax_auth_clear'),
    detect: (id: AppId) => invoke<DetectResult>('app_detect', { id }),
    locateApp: (id: AppId) => invoke<LocateResult>('app_locate', { id }),
    pickPath: (kind: 'file' | 'directory') => invoke<string | null>('path_pick', { kind }),
    probeAll: () => invoke('probe_all'),
    runNow: (ids?: AppId[]) => invoke('run_now', { ids }),
    checkUpdates: () => invoke('update_check', { manual: true }),
    testUpdateMirrors: () => invoke<UpdateMirror[]>('update_mirrors'),
    downloadUpdate: (mirrorId: string) => invoke('update_download', { mirrorId }),
    fetchReleaseNotes: (version: string) => invoke<string>('release_notes', { version }),
    onUpdateStatus: (callback) => subscribe<UpdateStatus>('update:status', callback),
    onOpenSettingsAbout: (callback) => subscribe<void>('ui:settings-about', () => callback()),
    installUpdate: () => invoke('update_install'),
    getLogs: () => invoke<LogEntry[]>('logs_get'),
    clearLogs: () => invoke('logs_clear'),
    exportLogs: () => invoke<string | null>('logs_export'),
    getPopupData: () => invoke<PopupData | null>('popup_data'),
    onPopupUpdate: (callback) => subscribe<PopupData>('popup:update', callback),
    onPopupDismiss: (callback) => subscribe<void>('popup:dismiss', () => callback()),
    onPopupPhase: (callback) => subscribe<PopupPhasePayload>('popup:phase', callback),
    popupCancel: () => invoke('popup_cancel'),
    getAttentionData: () => invoke<AttentionData | null>('attention_data'),
    onAttentionUpdate: (callback) => subscribe<AttentionData>('attention:update', callback),
    attentionDismiss: () => invoke('attention_dismiss'),
    attentionOpen: (id: AppId) => invoke('attention_open', { id }),
    onAttentionFocus: (callback) => subscribe<{ appId: AppId }>('ui:attention', callback),
    answerDoubaoRestart: (accept: boolean) => invoke('doubao_restart_answer', { accept }),
    openExternal: (url: string) => invoke('open_external', { url }),
    openPath: (path: string) => invoke('open_path', { path }),
    windowMinimize: () => invoke('window_minimize'),
    windowMaximize: () => invoke('window_maximize'),
    windowClose: () => invoke('window_close'),
  }

  window.autoCredit = api
}
