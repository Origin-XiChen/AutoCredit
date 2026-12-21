import { useState } from 'react'
import { APP_META, visibleAppIds } from '@shared/constants'
import type { AppId, BootstrapState, RunStatus } from '@shared/types'
import type { SettingsTab } from './Settings'
import {
  AppGlyph,
  IconArchive,
  IconBell,
  IconBolt,
  IconChevron,
  IconClock,
  IconRefresh,
  IconX,
  STATUS_META,
  StatusPill,
  Switch,
  appCheckinDateKey,
  checkedInCount,
  enabledCount,
  formatFullDate,
  formatLastSuccess,
  nextRunText,
  scheduleTime,
  statusMessage,
  totalCredits,
} from './ui'

interface OverviewProps {
  state: BootstrapState
  onToggleMaster: (next: boolean) => void | Promise<void>
  masterBusy: boolean
  onToggleApp: (id: AppId, next: boolean) => void | Promise<void>
  onRunNow: (id?: AppId) => void
  manualBusy: AppId | 'all' | null
  onDetect: (id: AppId) => void
  detecting: AppId | null
  onRefresh: () => void
  probing: boolean
  onOpenSettings: (tab: SettingsTab, app?: AppId) => void
}

function overallNext(state: BootstrapState, activeIds: AppId[]): string {
  if (!state.settings.masterEnabled) return '已暂停'
  if (!activeIds.length) return '暂无计划'
  const pending = activeIds.filter((id) => {
    const runtime = state.runtime[id]
    // 国际版、不在活动期等不可签到的程序不参与补签计时
    if (runtime.status === 'unavailable' || runtime.status === 'inactive') return false
    const today = appCheckinDateKey(id)
    return !(runtime.lastSuccessDate === today || (runtime.probeDate === today && runtime.todayCheckedIn))
  })
  if (!pending.length) return '明日'
  if (pending.some((id) => state.runtime[id].bootPending)) return '开机联网后'
  const now = new Date()
  const nowMinutes = now.getHours() * 60 + now.getMinutes()
  let earliest = Number.POSITIVE_INFINITY
  let overdue = false
  for (const id of pending) {
    const time = scheduleTime(id, state)
    const [h, m] = time.split(':').map(Number)
    const minutes = h * 60 + m
    if (minutes <= nowMinutes) overdue = true
    earliest = Math.min(earliest, minutes)
  }
  if (overdue) return '等待补签'
  const [h, m] = [Math.floor(earliest / 60), earliest % 60]
  return `今天 ${String(h).padStart(2, '0')}:${String(m).padStart(2, '0')}`
}

interface AppCardProps {
  id: AppId
  state: BootstrapState
  index: number
  onToggleApp: (id: AppId, next: boolean) => void | Promise<void>
  onRunNow: (id?: AppId) => void
  manualBusy: AppId | 'all' | null
  onDetect: (id: AppId) => void
  detecting: AppId | null
  onOpenSettings: (tab: SettingsTab, app?: AppId) => void
}

function AppCard({
  id,
  state,
  index,
  onToggleApp,
  onRunNow,
  manualBusy,
  onDetect,
  detecting,
  onOpenSettings,
}: AppCardProps) {
  const meta = APP_META[id]
  const app = state.apps[id]
  const runtime = state.runtime[id]
  const tone = STATUS_META[runtime.status]?.tone ?? 'neutral'
  const needsPat = !meta.autoAuth && !state.secrets[id]

  return (
    <article
      className={`app-card accent-${id}`}
      style={{ animationDelay: `${Math.min(index, 8) * 35}ms` }}
    >
      <header className="app-head">
        <AppGlyph id={id} size={42} />
        <div className="app-title">
          <h3>
            {meta.name}
            {app.useCustomTime && <i className="mini-badge">定时</i>}
          </h3>
          <span>{meta.autoAuth ? '自动读取登录态' : '个人访问令牌'}</span>
        </div>
        <Switch
          checked={app.enabled}
          onChange={(next) => onToggleApp(id, next)}
          label={`${meta.name} 签到开关`}
        />
      </header>

      <div className={`app-status tone-${tone}`}>
        <StatusPill status={runtime.status} />
        <p>{runtime.message}</p>
      </div>

      <div className="app-meta">
        <div>
          <span>下次签到</span>
          <strong>{nextRunText(id, state)}</strong>
        </div>
        <div>
          <span>当前积分</span>
          <strong>{runtime.credits ?? '—'}</strong>
        </div>
        <div>
          <span>最近成功</span>
          <strong>{formatLastSuccess(runtime.lastSuccessAt)}</strong>
        </div>
      </div>

      <footer className="app-actions">
        <button
          className="btn primary sm"
          onClick={() => onRunNow(id)}
          disabled={!app.enabled || manualBusy !== null}
        >
          {manualBusy === id ? (
            <>
              <span className="spinner tiny" />
              签到中
            </>
          ) : (
            '立即签到'
          )}
        </button>
        <button className="btn ghost sm" onClick={() => onDetect(id)} disabled={detecting === id}>
          {detecting === id ? (
            <>
              <span className="spinner tiny" />
              检测中
            </>
          ) : (
            '检测'
          )}
        </button>
        {needsPat && (
          <button className="btn link sm" onClick={() => onOpenSettings('apps', id)}>
            配置令牌
          </button>
        )}
      </footer>
    </article>
  )
}

export default function Overview({
  state,
  onToggleMaster,
  masterBusy,
  onToggleApp,
  onRunNow,
  manualBusy,
  onDetect,
  detecting,
  onRefresh,
  probing,
  onOpenSettings,
}: OverviewProps) {
  const [showInactiveModal, setShowInactiveModal] = useState(false)
  const done = checkedInCount(state)
  const enabled = enabledCount(state)
  const credits = totalCredits(state)
  const master = state.settings.masterEnabled
  const appIds = visibleAppIds(state.settings)
  const activeIds = appIds.filter((id) => state.apps[id].enabled)
  const inactiveIds = appIds.filter((id) => !state.apps[id].enabled)
  const next = overallNext(state, activeIds)
  const statusLabel = (status?: RunStatus): string =>
    status ? STATUS_META[status]?.label ?? status : '未知'
  const changedInactive = inactiveIds
    .map((id) => ({ id, meta: APP_META[id], runtime: state.runtime[id] }))
    .filter(
      ({ runtime }) =>
        runtime.disabledChangeStatus != null &&
        runtime.disabledBaselineStatus != null &&
        runtime.disabledChangeStatus !== runtime.disabledBaselineStatus,
    )
  const tickerItems = inactiveIds.map((id) => {
    const runtime = state.runtime[id]
    const tone = STATUS_META[runtime.status]?.tone ?? 'neutral'
    const text = statusMessage(id, state)?.trim() || STATUS_META[runtime.status]?.label || '状态未知'
    return { id, tone, text: `${APP_META[id].name} · ${text}` }
  })
  const tickerDuration = `${Math.max(18, tickerItems.length * 6)}s`
  const openInactiveModal = (): void => setShowInactiveModal(true)

  return (
    <div className="page overview-page">
      <div className="page-header">
        <div>
          <span className="eyebrow">{formatFullDate()}</span>
          <h1>今日签到</h1>
        </div>
        <div className="page-actions">
          <button className="btn ghost" onClick={onRefresh} disabled={probing}>
            <IconRefresh className={probing ? 'spin' : undefined} />
            {probing ? '检测中…' : '刷新状态'}
          </button>
          <button
            className="btn primary"
            onClick={() => onRunNow()}
            disabled={manualBusy !== null || enabled === 0}
          >
            {manualBusy === 'all' ? (
              <>
                <span className="spinner tiny" />
                签到中…
              </>
            ) : (
              <>
                <IconBolt />
                全部签到
              </>
            )}
          </button>
        </div>
      </div>

      <section className={`hero${master ? ' is-on' : ''}`}>
        <div className="hero-glow" />
        <div className="hero-copy">
          <span className="hero-kicker">
            <i className={`live-dot${master ? ' on' : ''}`} />
            主开关
          </span>
          <h2>{!master ? '自动签到已暂停' : activeIds.length ? '自动签到运行中' : '暂无已启用的程序'}</h2>
          <p>
            {!activeIds.length
              ? '在「已关闭」中选择要签到的程序。'
              : master
                ? `默认每天 ${state.settings.defaultTime} 为已启用的程序签到，设置了独立时间的程序按各自计划执行。`
                : '开启后，已启用的程序会按计划自动签到。'}
          </p>
          <div className="hero-stats">
            <div className="hero-stat">
              <strong>
                {done}
                <em>/{enabled}</em>
              </strong>
              <span>今日完成</span>
            </div>
            <div className="hero-stat">
              <strong>{credits > 0 ? `+${credits}` : '0'}</strong>
              <span>今日积分</span>
            </div>
            <div className="hero-stat">
              <strong className={next === '等待补签' ? 'warn-text' : undefined}>{next}</strong>
              <span>下一轮</span>
            </div>
          </div>
          {changedInactive.length > 0 && (
            <div className="hero-alert">
              <span className="hero-alert-icon">
                <IconBell size={16} />
              </span>
              <div className="hero-alert-copy">
                <strong>{changedInactive.length} 个已关闭程序状态有变化</strong>
                <span>
                  {changedInactive
                    .slice(0, 2)
                    .map(
                      ({ meta, runtime }) =>
                        `${meta.name}：${statusLabel(runtime.disabledBaselineStatus)} → ${statusLabel(runtime.disabledChangeStatus)}`,
                    )
                    .join(' · ')}
                  {changedInactive.length > 2 ? ` 等 ${changedInactive.length} 项` : ''}
                </span>
              </div>
              <button className="btn link sm" onClick={openInactiveModal}>
                查看
              </button>
            </div>
          )}
        </div>
        <div className="hero-control">
          <div className="hero-ring">
            <Switch
              large
              checked={master}
              onChange={onToggleMaster}
              disabled={masterBusy}
              label="自动签到主开关"
            />
          </div>
          <span>{!master ? '点击开启' : activeIds.length ? '按计划运行' : '暂无计划'}</span>
          {inactiveIds.length > 0 && (
            <button type="button" className="hero-disabled-btn" onClick={openInactiveModal}>
              <IconArchive size={13} />
              已关闭 {inactiveIds.length}
            </button>
          )}
        </div>
      </section>

      {tickerItems.length > 0 && (
        <button
          type="button"
          className="status-ticker"
          onClick={openInactiveModal}
          title="展开已关闭的签到"
          aria-label={`已关闭的签到状态：${tickerItems.map((item) => item.text).join('；')}`}
        >
          <span className="ticker-label">
            <IconArchive size={13} />
            已关闭
          </span>
          <span className="ticker-window">
            <span className="ticker-track" style={{ animationDuration: tickerDuration }}>
              {[...tickerItems, ...tickerItems].map((item, index) => (
                <span className="ticker-item" key={`${item.id}-${index}`}>
                  <i className={`ticker-dot tone-${item.tone}`} />
                  {item.text}
                </span>
              ))}
            </span>
          </span>
          <IconChevron size={14} className="ticker-chevron" />
        </button>
      )}

      <div className="active-head">
        <div>
          <span className="eyebrow">仪表盘</span>
          <h2>
            已启用 <em>{activeIds.length}</em>
          </h2>
        </div>
        <span className="active-summary">
          {master ? `下一轮 ${next}` : '已暂停'} · 今日 {done} 个完成
        </span>
      </div>

      {activeIds.length > 0 ? (
        <div className="app-grid">
          {activeIds.map((id, index) => (
            <AppCard
              key={id}
              id={id}
              state={state}
              index={index}
              onToggleApp={onToggleApp}
              onRunNow={onRunNow}
              manualBusy={manualBusy}
              onDetect={onDetect}
              detecting={detecting}
              onOpenSettings={onOpenSettings}
            />
          ))}
        </div>
      ) : (
        <div className="empty-state">
          <span className="empty-orb">
            <IconBolt size={22} />
          </span>
          <strong>所有程序均已关闭</strong>
          <p>点击主开关旁的「已关闭」按钮，打开管理窗口。</p>
        </div>
      )}

      <div className="notice">
        <IconClock size={18} />
        <p>
          <strong>签到提醒</strong>
          {state.settings.showCheckinPopup
            ? '签到前会弹出 10 秒倒计时，点击 × 可取消当天签到。全屏、游戏或演示时会静默签到。'
            : '已关闭倒计时提醒，定时签到会静默执行。'}
          已启用的程序需要重新登录或补充配置时，仍会单独提醒。
        </p>
      </div>

      {showInactiveModal && (
        <div className="modal-backdrop" role="presentation" onClick={() => setShowInactiveModal(false)}>
          <div
            className="modal-card inactive-modal"
            role="dialog"
            aria-modal="true"
            aria-label="已关闭的签到"
            onClick={(event) => event.stopPropagation()}
          >
            <header className="inactive-modal-head">
              <div>
                <span className="eyebrow">关闭的签到</span>
                <h2>
                  已关闭的签到
                  <span className="inactive-count">{inactiveIds.length}</span>
                </h2>
                <p>这些程序不会自动签到，但会定期检查状态。</p>
              </div>
              <button
                type="button"
                className="modal-close"
                aria-label="关闭"
                onClick={() => setShowInactiveModal(false)}
              >
                <IconX size={16} />
              </button>
            </header>

            <div className="inactive-modal-list">
              {inactiveIds.length > 0 ? (
                inactiveIds.map((id) => {
                  const meta = APP_META[id]
                  const runtime = state.runtime[id]
                  const changed =
                    runtime.disabledChangeStatus != null &&
                    runtime.disabledBaselineStatus != null &&
                    runtime.disabledChangeStatus !== runtime.disabledBaselineStatus
                  return (
                    <div className={`inactive-row${changed ? ' has-change' : ''}`} key={id}>
                      <AppGlyph id={id} size={34} />
                      <div className="inactive-copy">
                        <strong>{meta.name}</strong>
                        <small>{statusMessage(id, state) || meta.description}</small>
                        {changed && (
                          <em className="inactive-change">
                            状态变化：{statusLabel(runtime.disabledBaselineStatus)} →{' '}
                            {statusLabel(runtime.disabledChangeStatus)}
                          </em>
                        )}
                      </div>
                      <button className="btn ghost sm" onClick={() => onOpenSettings('apps', id)}>
                        设置
                      </button>
                      <Switch
                        checked={false}
                        onChange={(nextEnabled) => onToggleApp(id, nextEnabled)}
                        label={`启用 ${meta.name}`}
                      />
                    </div>
                  )
                })
              ) : (
                <div className="inactive-empty">所有程序都已启用</div>
              )}
            </div>

            <div className="modal-actions inactive-modal-actions">
              <button className="btn ghost" onClick={() => setShowInactiveModal(false)}>
                关闭
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  )
}
