import { useEffect, useRef, useState } from 'react'
import type { ReactNode } from 'react'
import { APP_META, visibleAppIds } from '@shared/constants'
import type {
  AppId,
  AppConfig,
  BootstrapState,
  GlobalSettings,
  MinimaxAuthStart,
  MinimaxAuthStatus,
  SavePatResult,
  UpdateStatus,
} from '@shared/types'
import {
  AppGlyph,
  IconExternal,
  IconFolder,
  IconRefresh,
  IconShield,
  StatusPill,
  Switch,
  formatLastSuccess,
  nextRunText,
  scheduleTime,
  statusMessage,
} from './ui'

export type SettingsTab = 'startup' | 'apps' | 'general' | 'about'

interface SettingsPageProps {
  state: BootstrapState
  tab: SettingsTab
  onTabChange: (tab: SettingsTab) => void
  focusApp?: AppId
  onFocusHandled: () => void
  updateStatus: UpdateStatus | null
  onCheckUpdates: () => Promise<void>
  onToggleMaster: (next: boolean) => void | Promise<void>
  masterBusy: boolean
  onUpdateSettings: (patch: Partial<GlobalSettings>) => void | Promise<void>
  onUpdateApp: (id: AppId, patch: Partial<AppConfig>) => void | Promise<void>
  onDetect: (id: AppId) => void
  detecting: AppId | null
  onSavePat: (id: AppId, pat: string) => Promise<SavePatResult>
  onClearPat: (id: AppId) => void | Promise<void>
  onProbeAll: () => void
  probing: boolean
  onExportLogs: () => void
  onOpenLogs: () => void
  notify: (text: string, tone?: 'info' | 'success' | 'error') => void
}

const TABS: Array<{ id: SettingsTab; label: string }> = [
  { id: 'startup', label: '启动与时间' },
  { id: 'apps', label: '程序与账号' },
  { id: 'general', label: '通用' },
  { id: 'about', label: '关于' },
]

function isTime(value: string): boolean {
  return /^([01]\d|2[0-3]):[0-5]\d$/.test(value)
}

function Row({
  title,
  description,
  children,
}: {
  title: string
  description?: string
  children: ReactNode
}) {
  return (
    <div className="setting-row">
      <div className="setting-copy">
        <span>{title}</span>
        {description && <small>{description}</small>}
      </div>
      <div className="setting-control">{children}</div>
    </div>
  )
}

function Section({ title, description, children }: { title: string; description?: string; children: ReactNode }) {
  return (
    <section className="settings-section">
      <div className="section-heading">
        <h2>{title}</h2>
        {description && <p>{description}</p>}
      </div>
      <div className="panel">{children}</div>
    </section>
  )
}

function PatEditor({
  id,
  saved,
  onSave,
  onClear,
  onDetect,
  detecting,
}: {
  id: AppId
  saved: boolean
  onSave: (id: AppId, pat: string) => Promise<SavePatResult>
  onClear: (id: AppId) => void | Promise<void>
  onDetect: (id: AppId) => void
  detecting: AppId | null
}) {
  const [draft, setDraft] = useState('')
  const [saving, setSaving] = useState(false)
  const [clearing, setClearing] = useState(false)
  const [error, setError] = useState<string | undefined>()
  const meta = APP_META[id]

  useEffect(() => {
    if (saved) setDraft('')
  }, [saved])

  const submit = async (): Promise<void> => {
    const token = draft.trim()
    if (!token) {
      setError('请先粘贴个人访问令牌')
      return
    }
    setSaving(true)
    setError(undefined)
    try {
      const result = await onSave(id, token)
      if (!result.ok) {
        setError(result.message)
      } else {
        setDraft('')
      }
    } finally {
      setSaving(false)
    }
  }

  const clear = async (): Promise<void> => {
    setClearing(true)
    try {
      await Promise.resolve(onClear(id))
    } finally {
      setClearing(false)
    }
  }

  return (
    <div className="pat-editor">
      <div className="pat-status">
        <span className={`pat-dot${saved ? ' saved' : ''}`} />
        {saved ? '令牌已加密保存在本机' : '尚未保存令牌'}
        {meta.patUrl && (
          <button className="btn link sm" onClick={() => window.autoCredit.openExternal(meta.patUrl!)}>
            获取令牌
            <IconExternal />
          </button>
        )}
      </div>
      <div className="pat-input-row">
        <input
          className="input"
          type="password"
          value={draft}
          spellCheck={false}
          autoComplete="off"
          placeholder={saved ? '输入新的令牌可替换已保存的令牌' : '粘贴个人访问令牌（PAT）'}
          onChange={(event) => {
            setDraft(event.target.value)
            if (error) setError(undefined)
          }}
          onKeyDown={(event) => {
            if (event.key === 'Enter' && !saving) void submit()
          }}
        />
        <button className="btn primary" onClick={() => void submit()} disabled={saving || !draft.trim()}>
          {saving ? '验证中…' : '保存'}
        </button>
        {saved && (
          <button className="btn ghost danger-text" onClick={() => void clear()} disabled={clearing}>
            {clearing ? '清除中…' : '清除'}
          </button>
        )}
        <button className="btn ghost" onClick={() => onDetect(id)} disabled={detecting === id}>
          {detecting === id ? (
            <>
              <span className="spinner tiny" />
              检测中
            </>
          ) : (
            '检测'
          )}
        </button>
      </div>
      {error && <p className="pat-error">{error}</p>}
    </div>
  )
}

interface PathField {
  key: 'customPath' | 'customExePath'
  label: string
  kind: 'file' | 'directory'
  placeholder: string
}

const PATH_FIELDS: Partial<Record<AppId, PathField[]>> = {
  trae: [
    {
      key: 'customPath',
      label: '登录态',
      kind: 'directory',
      placeholder: '留空自动搜索，可填 storage.json 或所在目录',
    },
  ],
  workbuddy: [
    {
      key: 'customPath',
      label: '登录态',
      kind: 'directory',
      placeholder: '留空自动搜索，可填 workbuddy-desktop.info 或所在目录',
    },
    {
      key: 'customExePath',
      label: '客户端',
      kind: 'directory',
      placeholder: '留空自动搜索，可填 WorkBuddy.exe 或安装目录',
    },
  ],
  doubao: [
    {
      key: 'customExePath',
      label: '客户端',
      kind: 'directory',
      placeholder: '留空自动搜索，可填 Doubao.exe 或安装目录',
    },
  ],
}

function PathEditor({
  id,
  app,
  onUpdate,
  notify,
}: {
  id: AppId
  app: AppConfig
  onUpdate: (id: AppId, patch: Partial<AppConfig>) => void
  notify: (text: string, tone?: 'info' | 'success' | 'error') => void
}) {
  const fields = PATH_FIELDS[id]
  const [drafts, setDrafts] = useState<Record<string, string>>({})
  const [locating, setLocating] = useState(false)
  const [browsing, setBrowsing] = useState<string | null>(null)

  useEffect(() => {
    setDrafts({
      customPath: app.customPath ?? '',
      customExePath: app.customExePath ?? '',
    })
  }, [app.customPath, app.customExePath])

  if (!fields) return null

  const commit = (key: 'customPath' | 'customExePath', value: string): void => {
    const next = value.trim()
    if (next === (app[key] ?? '')) return
    onUpdate(id, { [key]: next })
  }

  const browse = async (field: PathField): Promise<void> => {
    setBrowsing(field.key)
    try {
      const selected = await window.autoCredit.pickPath(field.kind)
      if (!selected) return
      setDrafts((previous) => ({ ...previous, [field.key]: selected }))
      commit(field.key, selected)
    } finally {
      setBrowsing(null)
    }
  }

  const locate = async (): Promise<void> => {
    setLocating(true)
    try {
      const result = await window.autoCredit.locateApp(id)
      if (!result.ok) {
        notify(result.message, 'error')
        return
      }
      const patch: Partial<AppConfig> = {}
      if (result.dataPath && fields.some((field) => field.key === 'customPath')) {
        patch.customPath = result.dataPath
      }
      if (result.exePath && fields.some((field) => field.key === 'customExePath')) {
        patch.customExePath = result.exePath
      }
      if (!Object.keys(patch).length) {
        notify('未找到可用的路径，请手动填写', 'error')
        return
      }
      onUpdate(id, patch)
      notify(result.message, 'success')
    } finally {
      setLocating(false)
    }
  }

  return (
    <div className="path-editor">
      <div className="path-editor-head">
        <span>路径（留空时自动检测）</span>
        <button className="btn ghost sm" onClick={() => void locate()} disabled={locating}>
          <IconRefresh className={locating ? 'spin' : undefined} />
          {locating ? '搜索中…' : '自动搜索'}
        </button>
      </div>
      {fields.map((field) => (
        <div className="path-row" key={field.key}>
          <span>{field.label}</span>
          <input
            className="input"
            value={drafts[field.key] ?? ''}
            placeholder={field.placeholder}
            spellCheck={false}
            onChange={(event) =>
              setDrafts((previous) => ({ ...previous, [field.key]: event.target.value }))
            }
            onBlur={(event) => commit(field.key, event.target.value)}
            onKeyDown={(event) => {
              if (event.key !== 'Enter') return
              event.preventDefault()
              commit(field.key, (event.target as HTMLInputElement).value)
            }}
          />
          <button
            className="btn ghost sm"
            onClick={() => void browse(field)}
            disabled={browsing === field.key}
          >
            <IconFolder />
            {browsing === field.key ? '选择中…' : '浏览'}
          </button>
        </div>
      ))}
    </div>
  )
}

export default function SettingsPage({
  state,
  tab,
  onTabChange,
  focusApp,
  onFocusHandled,
  updateStatus,
  onCheckUpdates,
  onToggleMaster,
  masterBusy,
  onUpdateSettings,
  onUpdateApp,
  onDetect,
  detecting,
  onSavePat,
  onClearPat,
  onProbeAll,
  probing,
  onExportLogs,
  onOpenLogs,
  notify,
}: SettingsPageProps) {
  const [highlight, setHighlight] = useState<AppId | undefined>()
  const [checkingUpdate, setCheckingUpdate] = useState(false)
  const [doubaoWarning, setDoubaoWarning] = useState(false)
  const [minimaxAuth, setMinimaxAuth] = useState<MinimaxAuthStatus | null>(null)
  const [minimaxFlow, setMinimaxFlow] = useState<MinimaxAuthStart | null>(null)
  const [minimaxBusy, setMinimaxBusy] = useState(false)
  const rowRefs = useRef<Record<string, HTMLElement | null>>({})
  const notifyRef = useRef(notify)
  notifyRef.current = notify
  const onFocusHandledRef = useRef(onFocusHandled)
  onFocusHandledRef.current = onFocusHandled
  const { settings } = state
  const appIds = visibleAppIds(settings)

  const refreshMinimaxAuth = async (): Promise<void> => {
    const status = await window.autoCredit.minimaxAuthStatus?.()
    if (status) setMinimaxAuth(status)
  }

  useEffect(() => {
    if (tab !== 'apps') return
    void refreshMinimaxAuth().catch(() => undefined)
  }, [tab])

  useEffect(() => {
    if (!minimaxFlow) return
    let alive = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const interval = Math.max(2, minimaxFlow.interval) * 1000
    const tick = async (): Promise<void> => {
      if (!alive) return
      try {
        const result = await window.autoCredit.minimaxAuthPoll?.()
        if (!alive) return
        if (!result) {
          setMinimaxFlow(null)
          return
        }
        if (result.state === 'pending') {
          timer = setTimeout(() => void tick(), interval)
          return
        }
        if (result.state === 'authorized') {
          const status = await window.autoCredit.minimaxAuthStatus?.()
          if (!alive) return
          if (status) setMinimaxAuth(status)
          setMinimaxFlow(null)
          notifyRef.current('MiniMax Code 独立授权成功', 'success')
          return
        }
        setMinimaxFlow(null)
        notifyRef.current(result.message ?? 'MiniMax Code 授权未完成，请重试', 'error')
      } catch (error) {
        if (!alive) return
        setMinimaxFlow(null)
        notifyRef.current(error instanceof Error ? error.message : String(error), 'error')
      }
    }
    timer = setTimeout(() => void tick(), interval)
    return () => {
      alive = false
      if (timer) clearTimeout(timer)
    }
  }, [minimaxFlow])

  useEffect(() => {
    if (!focusApp || tab !== 'apps') return
    const node = rowRefs.current[focusApp]
    if (!node) return
    node.scrollIntoView({ behavior: 'smooth', block: 'center' })
    setHighlight(focusApp)
    onFocusHandledRef.current()
  }, [focusApp, tab])

  useEffect(() => {
    if (!highlight) return
    const timer = setTimeout(() => setHighlight(undefined), 2200)
    return () => clearTimeout(timer)
  }, [highlight])

  const copyPath = async (path: string): Promise<void> => {
    try {
      await navigator.clipboard.writeText(path)
      notify('路径已复制')
    } catch {
      notify('复制失败，请手动选择路径', 'error')
    }
  }

  const changeDoubaoSilent = (next: boolean): void => {
    if (next) {
      setDoubaoWarning(true)
      return
    }
    void onUpdateSettings({ doubaoSilent: false })
  }

  const startMinimaxAuth = async (): Promise<void> => {
    setMinimaxBusy(true)
    try {
      const start = await window.autoCredit.minimaxAuthStart?.()
      if (!start) {
        notify('当前版本不支持 MiniMax Code 独立授权', 'error')
        return
      }
      setMinimaxFlow(start)
    } catch (error) {
      notify(error instanceof Error ? error.message : String(error), 'error')
    } finally {
      setMinimaxBusy(false)
    }
  }

  const cancelMinimaxAuth = (): void => {
    setMinimaxFlow(null)
    void window.autoCredit.minimaxAuthCancel?.()
  }

  const clearMinimaxAuth = async (): Promise<void> => {
    try {
      await window.autoCredit.minimaxAuthClear?.()
      await refreshMinimaxAuth()
      notify('已撤销 MiniMax Code 独立授权', 'success')
    } catch (error) {
      notify(error instanceof Error ? error.message : String(error), 'error')
    }
  }

  const checkUpdates = async (): Promise<void> => {
    setCheckingUpdate(true)
    try {
      await onCheckUpdates()
    } finally {
      setCheckingUpdate(false)
    }
  }

  return (
    <div className="page page-settings">
      <div className="page-header">
        <div>
          <span className="eyebrow">偏好设置</span>
          <h1>设置</h1>
        </div>
        <div className="settings-tabs">
          {TABS.map((item) => (
            <button
              key={item.id}
              className={tab === item.id ? 'active' : ''}
              onClick={() => onTabChange(item.id)}
            >
              {item.label}
            </button>
          ))}
        </div>
      </div>

      {tab === 'startup' && (
        <div className="settings-body">
          <Section title="启动" description="让 AutoCredit 保持在后台，安静地完成每日签到。">
            <Row title="主开关" description="关闭后所有定时签到暂停，已启用的程序也暂时不签到。">
              <Switch
                checked={settings.masterEnabled}
                onChange={onToggleMaster}
                disabled={masterBusy}
                label="自动签到主开关"
              />
            </Row>
            <Row title="开机自启动" description="登录 Windows 后自动启动，是否显示主界面由下一项决定。">
              <Switch
                checked={settings.autoLaunch}
                onChange={(autoLaunch) => onUpdateSettings({ autoLaunch })}
                label="开机自启动"
              />
            </Row>
            <Row title="开机自启动时最小化到托盘" description="开机启动时不显示主界面，仅在托盘运行；双击图标启动仍会打开主界面。">
              <Switch
                checked={settings.startMinimized}
                onChange={(startMinimized) => onUpdateSettings({ startMinimized })}
                label="开机自启动时最小化到托盘"
              />
            </Row>
            <Row title="关闭窗口时最小化到托盘" description="点击关闭按钮不会退出程序，签到计划继续运行。">
              <Switch
                checked={settings.closeToTray}
                onChange={(closeToTray) => onUpdateSettings({ closeToTray })}
                label="关闭窗口时最小化到托盘"
              />
            </Row>
            <Row
              title="签到提醒窗口"
              description="签到前在屏幕右下角显示 10 秒倒计时，可取消本次签到；关闭后直接静默签到。登录失效、配置缺失等需要手动处理的提醒始终显示，不受此开关影响。"
            >
              <Switch
                checked={settings.showCheckinPopup}
                onChange={(showCheckinPopup) => onUpdateSettings({ showCheckinPopup })}
                label="显示签到提醒窗口"
              />
            </Row>
          </Section>

          <Section title="签到时间" description="程序读取系统时间。错过签到时间后，只要电脑处于唤醒状态就会立即补签。">
            <Row title="默认签到时间" description="所有未开启独立时间的程序都使用这个时间。">
              <input
                className="time-input"
                type="time"
                value={settings.defaultTime}
                onChange={(event) => {
                  if (isTime(event.target.value)) onUpdateSettings({ defaultTime: event.target.value })
                }}
              />
            </Row>
            <Row
              title="开机联网后自动补签"
              description="开机或网络恢复后，如果已过今日签到时间，将立即补签；关闭后只在设定时间触发。"
            >
              <Switch
                checked={settings.bootCheckin}
                onChange={(bootCheckin) => onUpdateSettings({ bootCheckin })}
                label="开机联网后自动补签"
              />
            </Row>
            <Row
              title="开机联网后立即签到"
              description="所有已启用的程序在开机并联网后立即签到一次，忽略设定时间；断网时不消耗这次机会。"
            >
              <Switch
                checked={settings.bootImmediate}
                onChange={(bootImmediate) => onUpdateSettings({ bootImmediate })}
                label="所有程序开机联网后立即签到"
              />
            </Row>
            <div className="inline-note">
              <IconClockInline />
              <span>Qoder 系列每日 10:00 刷新：10:00 前的签到属于前一天，程序会自动按这个边界判断，不会误判为当天已完成。</span>
            </div>
          </Section>

          <Section
            title="独立签到时间"
            description="为每个程序单独设定签到时间；仅开启独立时间的程序可设置「开机联网后立即签到」，联网后忽略设定时间签到一次。"
          >
            {appIds.map((id) => {
              const app = state.apps[id]
              const meta = APP_META[id]
              return (
                <div className="time-row" key={id}>
                  <AppGlyph id={id} size={34} />
                  <div className="time-copy">
                    <span>{meta.name}</span>
                    <small>
                      {app.useCustomTime ? `每天 ${app.time} 签到` : `使用默认 ${settings.defaultTime}`}
                      {meta.checkinResetHour ? ` · 每日 ${meta.checkinResetHour}:00 刷新` : ''}
                    </small>
                    <div className="boot-check">
                      <Switch
                        checked={app.bootCheckin}
                        disabled={!app.useCustomTime}
                        onChange={(bootCheckin) => onUpdateApp(id, { bootCheckin })}
                        label={`${meta.name} 开机联网后立即签到`}
                      />
                      <span>开机联网后立即签到</span>
                    </div>
                  </div>
                  <Switch
                    checked={app.useCustomTime}
                    onChange={(useCustomTime) =>
                      onUpdateApp(id, useCustomTime ? { useCustomTime } : { useCustomTime, bootCheckin: false })
                    }
                    label={`${meta.name} 使用独立签到时间`}
                  />
                  <input
                    className="time-input"
                    type="time"
                    value={app.time}
                    disabled={!app.useCustomTime}
                    onChange={(event) => {
                      if (isTime(event.target.value)) onUpdateApp(id, { time: event.target.value })
                    }}
                  />
                </div>
              )
            })}
          </Section>
        </div>
      )}

      {tab === 'apps' && (
        <div className="settings-body">
          <div className="inline-note info-note">
            <IconShield size={18} />
            <span>
              主开关开启后，只会签到下面已启用的程序。Trae CN、WorkBuddy 自动读取本机客户端登录态；MiniMax Code 完成一次独立授权后由 AutoCredit 自动续期；Qoder 需要一次性保存个人访问令牌。
            </span>
          </div>

          {appIds.map((id) => {
            const app = state.apps[id]
            const runtime = state.runtime[id]
            const meta = APP_META[id]
            const saved = state.secrets[id]
            return (
              <section
                key={id}
                ref={(node) => {
                  rowRefs.current[id] = node
                }}
                className={`panel app-setting${highlight === id ? ' highlight' : ''}`}
              >
                <header className="app-setting-head">
                  <AppGlyph id={id} size={40} />
                  <div className="app-setting-title">
                    <h2>
                      {meta.name}
                      <span className="auth-badge">{meta.autoAuth ? '自动登录态' : 'PAT'}</span>
                      {id === 'doubao' && <span className="auth-badge">实验</span>}
                    </h2>
                    <p>{meta.description}</p>
                  </div>
                  <StatusPill status={app.enabled ? runtime.status : 'disabled'} />
                  <Switch
                    checked={app.enabled}
                    onChange={(enabled) => onUpdateApp(id, { enabled })}
                    label={`${meta.name} 签到开关`}
                  />
                </header>

                <div className="app-setting-meta">
                  <div>
                    <span>状态</span>
                    <strong>{statusMessage(id, state)}</strong>
                  </div>
                  <div>
                    <span>下次签到</span>
                    <strong>{nextRunText(id, state)}</strong>
                  </div>
                  <div>
                    <span>签到时间</span>
                    <strong>{scheduleTime(id, state)}</strong>
                  </div>
                  <div>
                    <span>最近成功</span>
                    <strong>{formatLastSuccess(runtime.lastSuccessAt)}</strong>
                  </div>
                </div>

                {meta.note && <p className="app-note">{meta.note}</p>}

                <PathEditor id={id} app={app} onUpdate={onUpdateApp} notify={notify} />

                {id === 'minimax' && (
                  <div className="app-mode-row">
                    <div className="app-mode-copy">
                      <span>独立授权</span>
                      <small>
                        {minimaxAuth?.authorized
                          ? `已授权${minimaxAuth.region === 'global' ? '（国际版）' : '（国内版）'}，AutoCredit 会自动续期，无需每天打开客户端。`
                          : '在浏览器确认一次设备码，之后由 AutoCredit 自动续期，不再依赖客户端登录状态。'}
                      </small>
                    </div>
                    <div className="app-mode-actions">
                      {minimaxAuth?.authorized && (
                        <button className="btn ghost sm" onClick={() => void clearMinimaxAuth()}>
                          撤销
                        </button>
                      )}
                      <button
                        className="btn ghost sm"
                        onClick={() => void startMinimaxAuth()}
                        disabled={minimaxBusy}
                      >
                        {minimaxBusy ? '准备中…' : minimaxAuth?.authorized ? '重新授权' : '立即授权'}
                      </button>
                    </div>
                  </div>
                )}

                {id === 'doubao' && (
                  <div className="app-mode-row">
                    <div className="app-mode-copy">
                      <span>静默签到（实验）</span>
                      <small>
                        读取本机豆包登录 Cookie 直接调用接口，不启动或重启客户端；仅个人账号支持，官方风控期间不可用。
                      </small>
                    </div>
                    <Switch
                      checked={settings.doubaoSilent}
                      onChange={changeDoubaoSilent}
                      label="豆包静默签到"
                    />
                  </div>
                )}

                {meta.autoAuth ? (
                  <div className="auto-auth-row">
                    <span className="auto-auth-hint">
                      <IconShield size={15} />
                      {meta.accountHint}
                    </span>
                    <button className="btn ghost sm" onClick={() => onDetect(id)} disabled={detecting === id}>
                      {detecting === id ? (
                        <>
                          <span className="spinner tiny" />
                          检测中
                        </>
                      ) : (
                        '检测登录态'
                      )}
                    </button>
                  </div>
                ) : (
                  <PatEditor
                    id={id}
                    saved={Boolean(saved)}
                    onSave={onSavePat}
                    onClear={onClearPat}
                    onDetect={onDetect}
                    detecting={detecting}
                  />
                )}
              </section>
            )
          })}
        </div>
      )}

      {tab === 'general' && (
        <div className="settings-body">
          <Section title="外观" description="AutoCredit 会跟随系统外观，也可以手动指定。">
            <Row title="主题" description="切换后立即生效。">
              <div className="segmented compact">
                {([
                  ['system', '跟随系统'],
                  ['light', '浅色'],
                  ['dark', '深色'],
                ] as const).map(([value, label]) => (
                  <button
                    key={value}
                    className={settings.theme === value ? 'active' : ''}
                    onClick={() => onUpdateSettings({ theme: value })}
                  >
                    {label}
                  </button>
                ))}
              </div>
            </Row>
            <Row title="日志保留" description="超过指定天数的旧日志会自动清理。">
              <select
                className="input select"
                value={settings.logRetentionDays}
                onChange={(event) => onUpdateSettings({ logRetentionDays: Number(event.target.value) })}
              >
                <option value={7}>7 天</option>
                <option value={14}>14 天</option>
                <option value={30}>30 天</option>
                <option value={90}>90 天</option>
              </select>
            </Row>
          </Section>

          <Section title="开发者模式" description="实验性功能默认隐藏，开启后才会出现在其他设置页中。">
            <Row
              title="开发者模式"
              description="开启后可看到豆包签到。豆包签到会启动本机豆包客户端，并通过调试端口模拟点击领取每日额度，可能随客户端更新失效。"
            >
              <Switch
                checked={settings.developerMode}
                onChange={(developerMode) => onUpdateSettings({ developerMode })}
                label="开发者模式"
              />
            </Row>
          </Section>

          <Section title="数据" description="配置、日志和令牌都保存在本机，不经过任何第三方服务器。">
            <Row title="数据目录" description={state.dataDir}>
              <button className="btn ghost sm" onClick={() => copyPath(state.dataDir)}>
                复制路径
              </button>
              <button className="btn ghost sm" onClick={() => void window.autoCredit.openPath(state.dataDir)}>
                <IconFolder />
                打开
              </button>
            </Row>
            <Row title="令牌存储" description="个人访问令牌使用 Windows 系统安全存储（DPAPI）加密。">
              <span className="secure-badge">
                <IconShield size={14} />
                已启用
              </span>
            </Row>
          </Section>
        </div>
      )}

      {tab === 'about' && (
        <div className="settings-body">
          <div className="about-hero">
            <span className="about-logo">AC</span>
            <div>
              <h2>AutoCredit</h2>
              <p>Trae CN · Qoder · Qoder CN · WorkBuddy · MiniMax Code 每日自动签到</p>
              <span className="about-version">版本 {state.version} · {state.isPackaged ? '正式版' : '开发版'}</span>
            </div>
          </div>

          <Section title="更新" description="程序启动时会自动检查 GitHub 上的新版本。你也可以点击下面的按钮，或右键托盘图标随时检查。">
            <Row title="检查更新" description={`当前版本 ${state.version}；发现新版本后会打开更新窗口，选择镜像下载并校验签名。`}>
              <button className="btn ghost sm" onClick={() => void checkUpdates()} disabled={checkingUpdate}>
                <IconRefresh className={checkingUpdate ? 'spin' : undefined} />
                {checkingUpdate ? '检查中…' : '检查更新'}
              </button>
            </Row>
            {updateStatus && (
              <div
                className={`update-status${
                  updateStatus.phase === 'latest'
                    ? ' is-success'
                    : updateStatus.phase === 'error'
                      ? ' is-error'
                      : ''
                }`}
              >
                {updateStatus.phase === 'checking' || updateStatus.phase === 'available' ? (
                  <IconRefresh className="spin" size={14} />
                ) : null}
                <span>{updateStatus.message}</span>
                {updateStatus.phase === 'ready' && (
                  <button
                    className="btn primary sm"
                    onClick={() => void window.autoCredit.installUpdate()}
                  >
                    重启并安装
                  </button>
                )}
                {(updateStatus.phase === 'available' ||
                  updateStatus.phase === 'downloading' ||
                  updateStatus.phase === 'ready') && (
                  <div
                    className={`update-progress${updateStatus.phase === 'ready' ? ' done' : ''}`}
                  >
                    <span
                      style={{
                        width: `${
                          updateStatus.phase === 'ready'
                            ? 100
                            : Math.round(updateStatus.progress ?? 0)
                        }%`,
                      }}
                    />
                  </div>
                )}
              </div>
            )}
            <Row title="接收 dev 版本" description="开启后会同时检查预发布（dev / beta）版本；关闭时只接收正式版本。">
              <Switch
                checked={settings.allowPrerelease}
                onChange={(allowPrerelease) => onUpdateSettings({ allowPrerelease })}
                label="接收 dev 版本更新"
              />
            </Row>
          </Section>

          <Section title="工作方式">
            <div className="about-text">
              <p>
                AutoCredit 在后台读取系统时间，到达设定时间后按设置弹出 10 秒倒计时提醒；期间未取消则依次为已启用的程序领取签到积分。
                全屏应用运行时不会弹出倒计时，会直接静默签到；休眠、锁屏恢复后会立即补签。登录态失效或配置缺失时会单独弹出处理提醒。
              </p>
              <p>
                Trae CN、WorkBuddy 使用本机客户端保存的登录态自动完成签到；MiniMax Code 可在设置中完成一次独立授权，之后由 AutoCredit 自动续期；Qoder 与 Qoder CN 使用你在设置中保存的个人访问令牌。
                所有令牌只保存在本机；Qoder 令牌与 MiniMax Code 独立授权都使用系统安全存储（DPAPI）加密，其他程序直接读取客户端登录态。
              </p>
            </div>
          </Section>

          <Section title="接口说明">
            <div className="about-text">
              <p>
                签到接口来自各客户端自身的网络请求，属于非公开接口。客户端更新后接口可能发生变化，届时日志中会出现失败原因，本程序也需要相应更新。
                本程序仅为你自己的本机账号完成每日签到，请遵守各平台的服务条款。
              </p>
            </div>
          </Section>

          <div className="about-actions">
            <button className="btn primary" onClick={onProbeAll} disabled={probing}>
              <IconRefresh className={probing ? 'spin' : undefined} />
              {probing ? '检测中…' : '检查全部状态'}
            </button>
            <button className="btn ghost" onClick={onOpenLogs}>
              查看日志
            </button>
            <button className="btn ghost" onClick={onExportLogs}>
              导出日志
            </button>
          </div>

          <div className="about-meta">
            <span>数据目录：{state.dataDir}</span>
            <span>日志目录：{state.logsDir}</span>
          </div>
        </div>
      )}

      {minimaxFlow && (
        <div className="modal-backdrop" role="presentation" onClick={cancelMinimaxAuth}>
          <div
            className="modal-card warning-modal"
            role="dialog"
            aria-modal="true"
            onClick={(event) => event.stopPropagation()}
          >
            <h2>授权 MiniMax Code</h2>
            <p>浏览器已打开授权页面。确认下面的设备码后，这里会自动完成授权。</p>
            <div className="auth-code">{minimaxFlow.userCode}</div>
            <p className="auth-url">{minimaxFlow.verificationUri}</p>
            <p className="auth-hint">
              设备码约 {Math.max(1, Math.round(minimaxFlow.expiresIn / 60))} 分钟内有效，正在等待确认…
            </p>
            <div className="modal-actions">
              <button className="btn ghost" onClick={cancelMinimaxAuth}>
                取消
              </button>
              <button
                className="btn primary"
                onClick={() => void window.autoCredit.openExternal(minimaxFlow.verificationUriComplete)}
              >
                打开授权页面
              </button>
            </div>
          </div>
        </div>
      )}

      {doubaoWarning && (
        <div className="modal-backdrop" role="presentation" onClick={() => setDoubaoWarning(false)}>
          <div
            className="modal-card warning-modal"
            role="dialog"
            aria-modal="true"
            onClick={(event) => event.stopPropagation()}
          >
            <h2>开启豆包静默签到？</h2>
            <p>
              静默签到会直接读取本机豆包客户端的登录 Cookie，并调用豆包非公开接口完成签到。请确认你了解以下风险：
            </p>
            <ul>
              <li>Cookie 只在本机内存中解密使用，不保存、不上传、不写入日志。</li>
              <li>这不是官方开放接口，豆包可能随时调整或加入风控；触发 710010702 风控时无法签到，反复重试会加重。</li>
              <li>仅个人豆包账号有每日签到任务，企业 / 飞书工作账号不适用。</li>
              <li>客户端升级可能导致 Cookie 读取失败；失败时可关闭此开关，回退到客户端模拟点击模式。</li>
            </ul>
            <div className="modal-actions">
              <button className="btn ghost" onClick={() => setDoubaoWarning(false)}>
                取消
              </button>
              <button
                className="btn primary"
                onClick={() => {
                  setDoubaoWarning(false)
                  void onUpdateSettings({ doubaoSilent: true })
                }}
              >
                仍要开启
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  )
}

function IconClockInline() {
  return (
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.8" strokeLinecap="round">
      <circle cx="12" cy="12" r="8.5" />
      <path d="M12 7.5V12l3 2" />
    </svg>
  )
}
