import { useEffect, useRef, useState } from 'react'
import { visibleAppIds } from '@shared/constants'
import type { AppConfig, AppId, BootstrapState, LogEntry, UpdateMirror, UpdateStatus } from '@shared/types'
import type { SettingsTab } from './Settings'
import SettingsPage from './Settings'
import LogsPage from './Logs'
import Overview from './Overview'
import Markdown from './Markdown'
import { IconHome, IconLogs, IconSettings, IconCheck, IconChevron } from './ui'

type Page = 'overview' | 'logs' | 'settings'

interface ToastState {
  id: number
  text: string
  tone: 'info' | 'success' | 'error'
}

export default function App() {
  const [state, setState] = useState<BootstrapState | null>(null)
  const [logs, setLogs] = useState<LogEntry[]>([])
  const [page, setPage] = useState<Page>('overview')
  const [settingsTab, setSettingsTab] = useState<SettingsTab>('startup')
  const [focusApp, setFocusApp] = useState<AppId | undefined>()
  const [toast, setToast] = useState<ToastState | null>(null)
  const [masterBusy, setMasterBusy] = useState(false)
  const [manualBusy, setManualBusy] = useState<AppId | 'all' | null>(null)
  const [detecting, setDetecting] = useState<AppId | null>(null)
  const [probing, setProbing] = useState(false)
  const [updateNotice, setUpdateNotice] = useState<UpdateStatus | null>(null)
  const [lastUpdateStatus, setLastUpdateStatus] = useState<UpdateStatus | null>(null)
  const [updateMirrors, setUpdateMirrors] = useState<UpdateMirror[] | null>(null)
  const [mirrorsBusy, setMirrorsBusy] = useState(false)
  const [releaseNotes, setReleaseNotes] = useState<string | null>(null)
  const [pickerOpen, setPickerOpen] = useState(false)
  const [selectedMirror, setSelectedMirror] = useState('')
  const pickerRef = useRef<HTMLDivElement>(null)
  const toastId = useRef(0)
  const dismissedUpdate = useRef<string | null>(null)

  const acceptState = (next: BootstrapState): void => {
    setState((current) =>
      current?.revision != null && next.revision != null && next.revision <= current.revision
        ? current
        : next,
    )
  }

  const networkOnline = state?.network?.online ?? true
  const hasEnabledApps = state && visibleAppIds(state.settings).some((id) => state.apps[id]?.enabled)
  const failedCount = state
    ? visibleAppIds(state.settings).filter(
        (id) => state.apps[id]?.enabled && state.runtime[id]?.status === 'failed',
      ).length
    : 0
  const statusTone = !state
    ? ''
    : !state.settings.masterEnabled || !hasEnabledApps
      ? ''
      : !networkOnline
        ? ' offline'
        : failedCount > 0
          ? ' error'
          : ' active'
  const statusText = !state
    ? '正在加载…'
    : !state.settings.masterEnabled
      ? '自动签到已暂停'
      : !hasEnabledApps
        ? '暂无已启用的程序'
        : !networkOnline
          ? '网络已断开，联网后自动重试'
          : failedCount > 0
            ? `${failedCount} 个签到异常`
            : '自动签到运行中'

  useEffect(() => {
    let active = true
    let stateUpdated = false
    const offState = window.autoCredit.onState((next) => {
      if (!active) return
      stateUpdated = true
      acceptState(next)
    })
    const offLog = window.autoCredit.onLog((entry) => {
      setLogs((previous) => [entry, ...previous].slice(0, 2000))
    })
    const offUpdate = window.autoCredit.onUpdateStatus((status) => {
      setLastUpdateStatus(status)
      if (status.phase === 'error') {
        if (!status.version || dismissedUpdate.current === status.version) return
        setUpdateNotice((previous) =>
          previous && previous.version === status.version
            ? { ...previous, phase: 'error', message: status.message }
            : previous,
        )
        return
      }
      if (
        status.phase !== 'available' &&
        status.phase !== 'downloading' &&
        status.phase !== 'ready'
      ) {
        return
      }
      if (!status.version || dismissedUpdate.current === status.version) return
      setUpdateNotice(status)
    })
    const offAbout = window.autoCredit.onOpenSettingsAbout(() => {
      // 托盘“检查更新”属于手动操作，允许重新打开之前稍后的更新。
      dismissedUpdate.current = null
      setPage('settings')
      setSettingsTab('about')
    })
    const offAttention = window.autoCredit.onAttentionFocus?.((payload) => {
      setSettingsTab('apps')
      setFocusApp(payload.appId)
      setPage('settings')
    })

    void window.autoCredit
      .getState()
      .then((initial) => {
        if (active && (!stateUpdated || initial.revision != null)) acceptState(initial)
      })
      .catch(() => {
        if (active && !stateUpdated) setState(null)
      })
    void window.autoCredit
      .getLogs()
      .then((initialLogs) => {
        if (!active) return
        const initial = [...initialLogs].reverse()
        setLogs((previous) => {
          const merged = new Map<number, LogEntry>()
          for (const entry of initial) merged.set(entry.id, entry)
          for (const entry of previous) merged.set(entry.id, entry)
          return [...merged.values()]
            .sort((a, b) => b.ts - a.ts || b.id - a.id)
            .slice(0, 2000)
        })
      })
      .catch(() => {})

    return () => {
      active = false
      offState()
      offLog()
      offUpdate()
      offAbout()
      offAttention?.()
    }
  }, [])

  useEffect(() => {
    if (!toast) return
    const timer = setTimeout(() => setToast((current) => (current?.id === toast.id ? null : current)), 2800)
    return () => clearTimeout(timer)
  }, [toast])

  useEffect(() => {
    const theme = state?.settings.theme ?? 'system'
    const query = window.matchMedia('(prefers-color-scheme: dark)')
    const apply = (): void => {
      document.documentElement.dataset.theme =
        theme === 'system' ? (query.matches ? 'dark' : 'light') : theme
    }
    apply()
    query.addEventListener('change', apply)
    return () => query.removeEventListener('change', apply)
  }, [state?.settings.theme])

  useEffect(() => {
    const version = updateNotice?.version
    if (!version) return
    setPickerOpen(false)
    setSelectedMirror('')
    let active = true
    setReleaseNotes(null)
    const fetchNotes = window.autoCredit.fetchReleaseNotes
    if (!fetchNotes) return
    void fetchNotes(version)
      .then((body) => {
        if (active && body.trim()) setReleaseNotes(body)
      })
      .catch(() => {})
    return () => {
      active = false
    }
  }, [updateNotice?.version])

  useEffect(() => {
    if (updateNotice?.phase !== 'available') return
    let active = true
    setMirrorsBusy(true)
    setUpdateMirrors(null)
    const test = window.autoCredit.testUpdateMirrors
    if (!test) {
      setMirrorsBusy(false)
      setUpdateMirrors([])
      return
    }
    void test()
      .then((list) => {
        if (active) setUpdateMirrors(list)
      })
      .catch(() => {
        if (active) setUpdateMirrors([])
      })
      .finally(() => {
        if (active) setMirrorsBusy(false)
      })
    return () => {
      active = false
      setMirrorsBusy(false)
    }
  }, [updateNotice?.version, updateNotice?.phase])

  // 点纸片与选择行之外的地方收起；capture 阶段监听，避免被弹窗的 stopPropagation 吃掉
  useEffect(() => {
    if (!pickerOpen) return
    const onDown = (event: MouseEvent): void => {
      if (!pickerRef.current?.contains(event.target as Node)) setPickerOpen(false)
    }
    document.addEventListener('mousedown', onDown, true)
    return () => document.removeEventListener('mousedown', onDown, true)
  }, [pickerOpen])

  const notify = (text: string, tone: ToastState['tone'] = 'info'): void => {
    toastId.current += 1
    setToast({ id: toastId.current, text, tone })
  }

  const dismissUpdate = (): void => {
    if (updateNotice?.version) dismissedUpdate.current = updateNotice.version
    setUpdateNotice(null)
    setUpdateMirrors(null)
    setReleaseNotes(null)
  }

  const retestMirrors = async (): Promise<void> => {
    const test = window.autoCredit.testUpdateMirrors
    if (!test) return
    setMirrorsBusy(true)
    try {
      setUpdateMirrors(await test())
    } catch {
      setUpdateMirrors([])
    } finally {
      setMirrorsBusy(false)
    }
  }

  const downloadFromMirror = (mirror: UpdateMirror): void => {
    const download = window.autoCredit.downloadUpdate
    if (!download) return
    void download(mirror.id).catch((error) => {
      notify(error instanceof Error ? error.message : '下载失败', 'error')
    })
  }

  const updateProgress = !updateNotice
    ? 0
    : updateNotice.phase === 'ready'
      ? 100
      : Math.round(updateNotice.progress ?? 0)

  const updateNotes = releaseNotes ?? updateNotice?.notes
  const pickerVisible =
    updateNotice?.phase === 'available' ||
    updateNotice?.phase === 'downloading' ||
    updateNotice?.phase === 'error'
  const chosenMirror = updateMirrors?.find((mirror) => mirror.id === selectedMirror) ?? null
  const updateHint = !updateNotice
    ? ''
    : updateNotice.phase === 'ready'
      ? '下载和签名校验完成，重启应用即可安装。'
      : updateNotice.phase === 'downloading'
        ? `正在下载新版本… ${updateProgress}%`
        : updateNotice.phase === 'error'
          ? updateNotice.message
          : mirrorsBusy
            ? '正在测试所有镜像的速度…'
            : '选择下载镜像后开始下载；测速未通过的源也可以尝试。'
  const primaryDisabled =
    !updateNotice ||
    updateNotice.phase === 'downloading' ||
    (updateNotice.phase !== 'ready' && !chosenMirror)
  const primaryLabel = !updateNotice
    ? '请选择镜像'
    : updateNotice.phase === 'ready'
      ? '立即重启更新'
      : updateNotice.phase === 'downloading'
        ? '下载中…'
        : !chosenMirror
          ? '请选择镜像'
          : updateNotice.phase === 'error'
            ? '重试下载'
            : '下载更新'

  const saveChange = async (task: Promise<BootstrapState | void>): Promise<boolean> => {
    let timer: number | undefined
    try {
      // 旧版桥接无回执，主动读回；超时后到达的快照仍按序号合并。
      const confirmed = task.then(async (saved) => acceptState(saved ?? await window.autoCredit.getState()))
      await Promise.race([
        confirmed,
        new Promise<never>((_, reject) => {
          timer = window.setTimeout(() => reject(new Error('保存超时，请确认开关状态后重试')), 5000)
        }),
      ])
      return true
    } catch (error) {
      notify(error instanceof Error ? error.message : typeof error === 'string' ? error : '保存失败', 'error')
      return false
    } finally {
      window.clearTimeout(timer)
    }
  }

  const toggleMaster = async (next: boolean): Promise<void> => {
    setMasterBusy(true)
    try {
      if (await saveChange(window.autoCredit.setMaster(next))) {
        notify(next ? '自动签到已开启' : '自动签到已暂停', next ? 'success' : 'info')
      }
    } finally {
      setMasterBusy(false)
    }
  }

  const updateApp = async (id: AppId, patch: Partial<AppConfig>): Promise<void> => {
    await saveChange(window.autoCredit.updateApp(id, patch))
  }

  const runNow = async (id?: AppId): Promise<void> => {
    setManualBusy(id ?? 'all')
    try {
      await window.autoCredit.runNow(id ? [id] : undefined)
      notify(id ? '已执行签到流程' : '全部签到流程已执行')
    } catch (error) {
      notify(error instanceof Error ? error.message : '签到失败', 'error')
    } finally {
      setManualBusy(null)
    }
  }

  const detect = async (id: AppId): Promise<void> => {
    setDetecting(id)
    try {
      const result = await window.autoCredit.detect(id)
      notify(result.message, result.ok ? 'success' : 'error')
    } catch (error) {
      notify(error instanceof Error ? error.message : '检测失败', 'error')
    } finally {
      setDetecting(null)
    }
  }

  const probeAll = async (): Promise<void> => {
    setProbing(true)
    try {
      await window.autoCredit.probeAll()
      notify('状态检测完成')
    } catch (error) {
      notify(error instanceof Error ? error.message : '检测失败', 'error')
    } finally {
      setProbing(false)
    }
  }

  const openSettings = (tab: SettingsTab = 'startup', app?: AppId): void => {
    setSettingsTab(tab)
    setFocusApp(app)
    setPage('settings')
  }

  const clearLogs = async (): Promise<void> => {
    try {
      await window.autoCredit.clearLogs()
      setLogs([])
      notify('日志已清空')
    } catch (error) {
      notify(error instanceof Error ? error.message : '清空失败', 'error')
    }
  }

  const exportLogs = async (): Promise<void> => {
    try {
      const path = await window.autoCredit.exportLogs()
      if (path) notify(`日志已导出到 ${path}`, 'success')
    } catch (error) {
      notify(error instanceof Error ? error.message : '导出失败', 'error')
    }
  }

  return (
    <div className="window">
      <div className="shell">
        <header className="titlebar" data-tauri-drag-region onDoubleClick={() => window.autoCredit.windowMaximize()}>
          <div className="traffic">
            <button className="traffic-btn close" aria-label="关闭" onClick={() => window.autoCredit.windowClose()}>
              <span>✕</span>
            </button>
            <button className="traffic-btn min" aria-label="最小化" onClick={() => window.autoCredit.windowMinimize()}>
              <span>−</span>
            </button>
            <button className="traffic-btn max" aria-label="最大化" onClick={() => window.autoCredit.windowMaximize()}>
              <span>+</span>
            </button>
          </div>
          <div className="titlebar-title" data-tauri-drag-region>AutoCredit</div>
          <div className={`titlebar-status${statusTone}`} data-tauri-drag-region>
            <i />
            {statusText}
          </div>
        </header>

        <div className="layout">
          <aside className="sidebar">
            <div className="brand">
              <span className="brand-logo">
                <IconCheck size={18} />
              </span>
              <span className="brand-text">
                <strong>AutoCredit</strong>
                <small>每日静默签到</small>
              </span>
            </div>

            <nav className="nav">
              <button className={`nav-item${page === 'overview' ? ' active' : ''}`} onClick={() => setPage('overview')}>
                <IconHome />
                <span>总览</span>
              </button>
              <button className={`nav-item${page === 'logs' ? ' active' : ''}`} onClick={() => setPage('logs')}>
                <IconLogs />
                <span>日志</span>
                {logs.length > 0 && <i className="nav-count">{logs.length > 99 ? '99+' : logs.length}</i>}
              </button>
              <button className={`nav-item${page === 'settings' ? ' active' : ''}`} onClick={() => setPage('settings')}>
                <IconSettings />
                <span>设置</span>
              </button>
            </nav>

            <div className="sidebar-footer">
              <div className="master-card">
                <div className="master-text">
                  <span>自动签到</span>
                  <small>{state?.settings.masterEnabled ? '主开关已开启' : '主开关已关闭'}</small>
                </div>
                <button
                  type="button"
                  role="switch"
                  aria-checked={Boolean(state?.settings.masterEnabled)}
                  aria-label="自动签到主开关"
                  className={`master-switch${state?.settings.masterEnabled ? ' on' : ''}`}
                  disabled={!state || masterBusy}
                  aria-busy={masterBusy || undefined}
                  onClick={() => toggleMaster(!state?.settings.masterEnabled)}
                >
                  <i />
                </button>
              </div>
              <div className="version-line">
                <span>v{state?.version ?? '1.0.0'}</span>
                <span>静默运行 · 不打扰</span>
              </div>
            </div>
          </aside>

          <main className="content">
            {!state ? (
              <div className="loading">
                <span className="spinner" />
                <p>正在读取本地配置…</p>
              </div>
            ) : page === 'overview' ? (
              <Overview
                state={state}
                onToggleMaster={toggleMaster}
                masterBusy={masterBusy}
                onToggleApp={(id, enabled) => updateApp(id, { enabled })}
                onRunNow={runNow}
                manualBusy={manualBusy}
                onDetect={detect}
                detecting={detecting}
                onRefresh={probeAll}
                probing={probing}
                onOpenSettings={openSettings}
              />
            ) : page === 'logs' ? (
              <LogsPage
                logs={logs}
                developerMode={state.settings.developerMode}
                onClear={clearLogs}
                onExport={exportLogs}
              />
            ) : (
              <SettingsPage
                state={state}
                tab={settingsTab}
                onTabChange={setSettingsTab}
                focusApp={focusApp}
                onFocusHandled={() => setFocusApp(undefined)}
                updateStatus={lastUpdateStatus}
                onCheckUpdates={async () => {
                  dismissedUpdate.current = null
                  await window.autoCredit.checkUpdates()
                }}
                onToggleMaster={toggleMaster}
                masterBusy={masterBusy}
                onUpdateSettings={async (patch) => {
                  await saveChange(window.autoCredit.updateSettings(patch))
                }}
                onUpdateApp={updateApp}
                onDetect={detect}
                detecting={detecting}
                onSavePat={async (id, pat) => {
                  try {
                    const result = await window.autoCredit.savePat(id, pat)
                    notify(result.message, result.ok ? 'success' : 'error')
                    return result
                  } catch (error) {
                    const message = error instanceof Error ? error.message : '保存失败'
                    notify(message, 'error')
                    return { ok: false, message }
                  }
                }}
                onClearPat={async (id) => {
                  try {
                    await window.autoCredit.clearPat(id)
                    notify('令牌已清除')
                  } catch (error) {
                    notify(error instanceof Error ? error.message : '清除失败', 'error')
                  }
                }}
                onProbeAll={probeAll}
                probing={probing}
                onExportLogs={exportLogs}
                onOpenLogs={() => setPage('logs')}
                notify={notify}
              />
            )}
          </main>
        </div>
      </div>

      {updateNotice && (
        <div className="modal-backdrop" role="presentation" onClick={dismissUpdate}>
          <div
            className="modal-card update-announce"
            role="dialog"
            aria-modal="true"
            onClick={(event) => event.stopPropagation()}
          >
            <div className="update-stage">
              <div className="update-body">
                <span className="eyebrow">版本公告</span>
                <h2>AutoCredit {updateNotice.version}</h2>
                <p className="update-hint">{updateHint}</p>
                {(updateNotice.phase === 'downloading' || updateNotice.phase === 'ready') && (
                  <div
                    className={`update-progress${updateNotice.phase === 'ready' ? ' done' : ''}`}
                    role="progressbar"
                    aria-valuemin={0}
                    aria-valuemax={100}
                    aria-valuenow={updateProgress}
                  >
                    <span style={{ width: `${updateProgress}%` }} />
                  </div>
                )}
                {updateNotes && (
                  <div className="update-notes">
                    <Markdown source={updateNotes} />
                  </div>
                )}
                {pickerVisible && (
                  <div className="mirror-picker" ref={pickerRef}>
                    <button
                      type="button"
                      className={`mirror-pick${pickerOpen ? ' is-open' : ''}${chosenMirror ? ' is-chosen' : ''}`}
                      disabled={updateMirrors === null}
                      aria-expanded={pickerOpen}
                      onClick={() => setPickerOpen((open) => !open)}
                    >
                      <span className="mirror-pick-name">
                        {updateMirrors === null
                          ? '正在测速各下载镜像…'
                          : chosenMirror
                            ? chosenMirror.label
                            : '选择下载镜像'}
                      </span>
                      {chosenMirror && (
                        <span className={`mirror-pick-speed ${chosenMirror.ok ? 'ok' : 'bad'}`}>
                          {chosenMirror.ok
                            ? `${Math.round(chosenMirror.speedKbps)} KB/s · ${chosenMirror.latencyMs} ms`
                            : chosenMirror.error ?? '测速未通过'}
                        </span>
                      )}
                      <IconChevron size={14} className="mirror-pick-chevron" />
                    </button>
                    {pickerOpen && updateMirrors !== null && (
                      <div className="mirror-sheet" role="listbox" aria-label="选择下载镜像">
                        <div className="mirror-head">
                          <span>下载镜像</span>
                          <button
                            type="button"
                            className="btn link"
                            disabled={mirrorsBusy || updateNotice.phase === 'downloading'}
                            onClick={() => void retestMirrors()}
                          >
                            {mirrorsBusy ? '测速中…' : '重新测速'}
                          </button>
                        </div>
                        <div className="mirror-scroll">
                          {updateMirrors.length > 0 ? (
                            updateMirrors.map((mirror) => (
                              <button
                                key={mirror.id}
                                type="button"
                                role="option"
                                aria-selected={selectedMirror === mirror.id}
                                className={`mirror-row${selectedMirror === mirror.id ? ' is-active' : ''}`}
                                disabled={updateNotice.phase === 'downloading'}
                                onClick={() => {
                                  setSelectedMirror(mirror.id)
                                  setPickerOpen(false)
                                }}
                              >
                                <span className="mirror-name">{mirror.label}</span>
                                <span className={`mirror-speed ${mirror.ok ? 'ok' : 'bad'}`}>
                                  {mirror.ok
                                    ? `${Math.round(mirror.speedKbps)} KB/s · ${mirror.latencyMs} ms`
                                    : mirror.error ?? '测速未通过'}
                                </span>
                                <span className="mirror-action">
                                  {selectedMirror === mirror.id ? '已选择' : mirror.ok ? '选择' : '仍可尝试'}
                                </span>
                              </button>
                            ))
                          ) : (
                            <div className="mirror-empty">暂时没有可用的镜像，请稍后重试。</div>
                          )}
                        </div>
                      </div>
                    )}
                  </div>
                )}
              </div>
            </div>
            <div className="modal-actions">
              <button className="btn ghost" onClick={dismissUpdate}>
                稍后
              </button>
              <button
                className="btn primary"
                disabled={primaryDisabled}
                onClick={() => {
                  if (updateNotice.phase === 'ready') {
                    void window.autoCredit.installUpdate()
                  } else if (chosenMirror) {
                    downloadFromMirror(chosenMirror)
                  }
                }}
              >
                {primaryLabel}
              </button>
            </div>
          </div>
        </div>
      )}

      {toast && (
        <div className={`toast tone-${toast.tone}`}>
          <span>{toast.text}</span>
        </div>
      )}
    </div>
  )
}
