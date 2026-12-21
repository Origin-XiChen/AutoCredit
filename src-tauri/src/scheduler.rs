use std::collections::HashMap;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager};

use crate::checkin::{self, AdapterContext, Outcome, ProbeResult, Readiness};
use crate::models::{
    app_meta, checkin_date_key, is_time_reached, local_date_key, now_iso, visible_app_ids, AppId,
    ConfigFile, LogLevel, PopupResult, PopupResultItem, PopupTone, RunStatus, APP_ORDER,
};
use crate::state::AppState;
use crate::store::AppRuntimePatch;

const TICK: Duration = Duration::from_secs(15);
const RETRY: Duration = Duration::from_secs(10 * 60);
const MAX_ATTEMPTS: u32 = 3;

#[derive(Clone, Copy)]
enum Trigger {
    Scheduled,
    Manual,
}

fn can_start(config: &ConfigFile, id: AppId, trigger: Trigger) -> bool {
    (matches!(trigger, Trigger::Manual) || config.settings.master_enabled)
        && visible_app_ids(&config.settings).contains(&id)
        && config.apps.get(&id).is_some_and(|app| app.enabled)
}

pub fn start(app: AppHandle) {
    {
        let state = app.state::<AppState>();
        let config = state.config_snapshot();
        let overdue = visible_app_ids(&config.settings)
            .into_iter()
            .filter(|id| {
                let Some(app_config) = config.apps.get(id) else {
                    return false;
                };
                if !app_config.enabled || done_today(&config, *id) || settled_today(&config, *id) {
                    return false;
                }
                is_time_reached(&schedule_time(&config, *id))
            })
            .collect::<Vec<_>>();
        let locked = state.boot_overdue.lock();
        if let Ok(mut guard) = locked {
            *guard = overdue;
        }
        let immediate = visible_app_ids(&config.settings)
            .into_iter()
            .filter(|id| {
                let Some(app_config) = config.apps.get(id) else {
                    return false;
                };
                if !app_config.enabled || done_today(&config, *id) {
                    return false;
                }
                // 公共开关对所有已启用程序生效；独立开关仅在开启独立时间后生效。
                config.settings.boot_immediate
                    || (app_config.use_custom_time && app_config.boot_checkin)
            })
            .collect::<Vec<_>>();
        let locked_immediate = state.boot_immediate.lock();
        if let Ok(mut guard) = locked_immediate {
            *guard = Some((local_date_key(), immediate.clone()));
        }
        if let Ok(mut store) = state.store.lock() {
            for id in APP_ORDER {
                store.update_runtime(
                    id,
                    AppRuntimePatch {
                        boot_pending: Some(false),
                        ..Default::default()
                    },
                );
            }
            for id in &immediate {
                store.update_runtime(
                    *id,
                    AppRuntimePatch {
                        boot_pending: Some(true),
                        ..Default::default()
                    },
                );
            }
        };
    }
    let disabled_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(60)).await;
        loop {
            probe_disabled(&disabled_handle).await;
            tokio::time::sleep(Duration::from_secs(15 * 60)).await;
        }
    });
    let probe_handle = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        probe_all(&probe_handle, None).await;
    });
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(Duration::from_secs(3)).await;
        tick(&app).await;
        loop {
            tokio::time::sleep(TICK).await;
            tick(&app).await;
        }
    });
}

pub async fn tick(app: &AppHandle) {
    let state = app.state::<AppState>();
    let _guard = state.scheduler_lock.lock().await;
    roll_date(app);
    if !current_config(app).settings.master_enabled {
        return;
    }

    let due = due_apps(app);
    if due.is_empty() {
        return;
    }
    // 开机立即签到是一次性触发：程序一旦进入 due，无论成功失败都从列表移除。
    // 否则 Qoder 在 10:00 切换签到日后，旧的立即签到标记会让它在 10:00 再次忽略设定时间。
    consume_boot_immediate(app, &due);

    let mut ready = Vec::new();
    for id in due {
        if !can_start(&current_config(app), id, Trigger::Scheduled) {
            continue;
        }
        let readiness = readiness_for(app, id);
        if !readiness.ready {
            write_runtime(
                app,
                id,
                AppRuntimePatch {
                    status: Some(readiness.status.unwrap_or_else(|| readiness_status(id))),
                    message: Some(readiness.message.clone()),
                    last_attempt_date: Some(Some(date_key(id))),
                    last_attempt_at: Some(Some(now_iso())),
                    attempts: Some(attempts_for(app, id).max(1)),
                    ..Default::default()
                },
            );
            state.logger.warn(
                format!("{}：{}", app_meta(id).name, readiness.message),
                Some(id),
            );
            continue;
        }
        if current_config(app).runtime.get(&id).map(|r| r.status) == Some(RunStatus::Running) {
            continue;
        }
        ready.push(id);
    }
    crate::attention::sync(app);
    emit_state(app);
    let config = current_config(app);
    ready.retain(|id| can_start(&config, *id, Trigger::Scheduled));
    if ready.is_empty() {
        return;
    }

    let names = ready
        .iter()
        .map(|id| app_meta(*id).name)
        .collect::<Vec<_>>()
        .join("、");

    let mut popup_flow = false;
    if !current_config(app).settings.show_checkin_popup {
        state
            .logger
            .info(format!("签到提醒窗口已关闭，直接为 {names} 签到"));
    } else {
        let notification = crate::fullscreen::get_notification_state(true);
        if notification.suppressed {
            state.logger.info(format!(
                "检测到{}，本次静默签到，不弹出提醒",
                if notification.reason.is_empty() {
                    "全屏 / 忙碌状态"
                } else {
                    notification.reason
                }
            ));
        } else {
            state.logger.info(format!("即将为 {names} 签到，10 秒倒计时开始"));
            match crate::popup::show(app.clone(), &state.popup, ready).await {
                crate::popup::PopupOutcome::Dismissed => return,
                crate::popup::PopupOutcome::Cancelled(ids) => {
                    for id in ids {
                        if !can_start(&current_config(app), id, Trigger::Scheduled) {
                            continue;
                        }
                        write_runtime(
                            app,
                            id,
                            AppRuntimePatch {
                                status: Some(RunStatus::Cancelled),
                                message: Some("今日签到已被取消，可在总览中手动签到".into()),
                                last_attempt_date: Some(Some(date_key(id))),
                                last_attempt_at: Some(Some(now_iso())),
                                ..Default::default()
                            },
                        );
                    }
                    state.logger.info("已取消倒计时名单中的今日签到");
                    emit_state(app);
                    return;
                }
                crate::popup::PopupOutcome::Started(ids) => {
                    ready = ids;
                    state.logger.info("倒计时结束，开始签到");
                    popup_flow = true;
                }
            }
        }
    }

    let mut results = Vec::new();
    for id in ready {
        if !can_start(&current_config(app), id, Trigger::Scheduled) {
            continue;
        }
        if id == AppId::Doubao && checkin::doubao::restart_needed(&context_for(app, id)).await {
            if !crate::prompt::ask_doubao_restart(app).await {
                let outcome = Outcome {
                    status: RunStatus::Unavailable,
                    message: "豆包正在使用中，已跳过重启以避免丢失未保存内容".into(),
                    credits: None,
                };
                apply_outcome(app, id, outcome.clone(), 0);
                results.push(PopupResultItem {
                    id,
                    name: app_meta(id).name.to_string(),
                    status: outcome.status,
                    credits: outcome.credits,
                });
                continue;
            }
            state.logger.info("已确认重启豆包，开始签到");
        }
        let Some(outcome) = execute(app, id, Trigger::Scheduled).await else {
            continue;
        };
        results.push(PopupResultItem {
            id,
            name: app_meta(id).name.to_string(),
            status: outcome.status,
            credits: outcome.credits,
        });
    }
    if popup_flow {
        crate::popup::finish(app, build_popup_result(results)).await;
    }
    emit_state(app);
}

/// 仅刷新已关闭程序的签到状态：更新状态但不触发任何签到或弹窗。
pub async fn probe_disabled(app: &AppHandle) {
    let state = app.state::<AppState>();
    roll_date(app);

    // 离线时不探测，避免把网络失败误判成签到状态变化。
    let online = state
        .network_online
        .load(std::sync::atomic::Ordering::Relaxed);
    let checked = state
        .network_checked_at
        .lock()
        .map(|value| value.is_some())
        .unwrap_or(false);
    if !online || !checked {
        return;
    }

    let config = current_config(app);
    let targets = visible_app_ids(&config.settings)
        .into_iter()
        .filter(|id| {
            config
                .apps
                .get(id)
                .map(|app| !app.enabled)
                .unwrap_or(false)
        })
        .collect::<Vec<_>>();
    if targets.is_empty() {
        return;
    }

    for id in targets {
        let ctx = context_for(app, id);
        // 网络探测不持有调度锁，只在写回结果时短暂加锁，避免阻塞定时签到。
        let result = checkin::adapter_for(id).probe(ctx).await;
        let _guard = state.scheduler_lock.lock().await;
        apply_probe(app, id, result);
    }
    emit_state(app);
}

pub async fn probe_all(app: &AppHandle, ids: Option<Vec<AppId>>) {
    let state = app.state::<AppState>();
    roll_date(app);

    let targets = ids.unwrap_or_else(|| active_app_ids(app));
    state.logger.info(format!(
        "正在检测 {} 的签到状态",
        targets
            .iter()
            .map(|id| app_meta(*id).name)
            .collect::<Vec<_>>()
            .join("、")
    ));

    for id in targets {
        let ctx = context_for(app, id);
        // 网络探测不持有调度锁，只在写回结果时短暂加锁，避免阻塞定时签到。
        let result = checkin::adapter_for(id).probe(ctx).await;
        let _guard = state.scheduler_lock.lock().await;
        apply_probe(app, id, result);
    }
    emit_state(app);
}

pub async fn run_now(app: &AppHandle, ids: Option<Vec<AppId>>) {
    let state = app.state::<AppState>();
    let _guard = state.scheduler_lock.lock().await;
    roll_date(app);

    let config = current_config(app);
    let mut targets = ids
        .filter(|ids| !ids.is_empty())
        .unwrap_or_else(|| visible_app_ids(&config.settings));
    targets.retain(|id| can_start(&config, *id, Trigger::Manual));

    if targets.is_empty() {
        state.logger.warn("没有可签到或已启用的程序", None);
        return;
    }

    state.logger.info(format!(
        "手动签到：{}",
        targets
            .iter()
            .map(|id| app_meta(*id).name)
            .collect::<Vec<_>>()
            .join("、")
    ));

    for id in targets {
        if !can_start(&current_config(app), id, Trigger::Manual) {
            continue;
        }
        let readiness = readiness_for(app, id);
        if !readiness.ready {
            write_runtime(
                app,
                id,
                AppRuntimePatch {
                    status: Some(readiness.status.unwrap_or_else(|| readiness_status(id))),
                    message: Some(readiness.message.clone()),
                    last_attempt_date: Some(Some(date_key(id))),
                    last_attempt_at: Some(Some(now_iso())),
                    attempts: Some(attempts_for(app, id).max(1)),
                    ..Default::default()
                },
            );
            state.logger.warn(
                format!("{}：{}", app_meta(id).name, readiness.message),
                Some(id),
            );
            continue;
        }
        if id == AppId::Doubao && checkin::doubao::restart_needed(&context_for(app, id)).await {
            if !crate::prompt::ask_doubao_restart(app).await {
                let outcome = Outcome {
                    status: RunStatus::Unavailable,
                    message: "豆包正在使用中，已跳过重启以避免丢失未保存内容".into(),
                    credits: None,
                };
                apply_outcome(app, id, outcome, 0);
                continue;
            }
            state.logger.info("已确认重启豆包，开始签到");
        }
        execute(app, id, Trigger::Manual).await;
    }
    crate::attention::sync(app);
    emit_state(app);
}

async fn execute(app: &AppHandle, id: AppId, trigger: Trigger) -> Option<Outcome> {
    let state = app.state::<AppState>();
    let started_at = now_iso();
    let today = date_key(id);
    let attempts = attempts_for(app, id) + 1;

    // 排队、倒计时和确认对话框期间均可关停。最终检查和标记开始必须在同一把锁内。
    {
        let mut store = state.store.lock().ok()?;
        if !can_start(&store.config, id, trigger) {
            return None;
        }
        store.update_runtime(
            id,
            AppRuntimePatch {
                status: Some(RunStatus::Running),
                message: Some("正在签到…".into()),
                attempts: Some(attempts),
                last_attempt_date: Some(Some(today)),
                last_attempt_at: Some(Some(started_at)),
                ..Default::default()
            },
        );
    }
    emit_state(app);
    state
        .logger
        .log(LogLevel::Info, Some(id), format!("开始签到 {}", app_meta(id).name));

    let ctx = context_for(app, id);
    let outcome = checkin::adapter_for(id).check_in(ctx).await;
    let result = outcome.clone();
    apply_outcome(app, id, outcome, attempts);
    Some(result)
}

fn apply_outcome(app: &AppHandle, id: AppId, outcome: Outcome, attempts: u32) {
    apply_outcome_inner(app, id, outcome, attempts);
    crate::attention::sync(app);
}

fn apply_outcome_inner(app: &AppHandle, id: AppId, outcome: Outcome, attempts: u32) {
    let state = app.state::<AppState>();
    let name = app_meta(id).name;
    let today = date_key(id);
    let current = runtime_of(app, id);

    match outcome.status {
        RunStatus::Success | RunStatus::Already => {
            let already = outcome.status == RunStatus::Already;
            let first = current.last_success_date.as_deref() != Some(today.as_str());
            write_runtime(
                app,
                id,
                AppRuntimePatch {
                    status: Some(if already {
                        RunStatus::Already
                    } else {
                        RunStatus::Success
                    }),
                    message: Some(outcome.message.clone()),
                    credits: Some(outcome.credits.or(current.credits)),
                    today_checked_in: Some(Some(true)),
                    probe_date: Some(Some(today.clone())),
                    last_success_date: Some(Some(today)),
                    last_success_at: Some(Some(if first || current.last_success_at.is_none() {
                        now_iso()
                    } else {
                        current.last_success_at.clone().unwrap_or_else(now_iso)
                    })),
                    ..Default::default()
                },
            );
            if already {
                state
                    .logger
                    .log(LogLevel::Info, Some(id), format!("{name}：{}", outcome.message));
            } else {
                state.logger.success(format!("{name}：{}", outcome.message), id);
            }
        }
        RunStatus::NeedsSetup | RunStatus::NeedsAuth | RunStatus::Unavailable => {
            write_runtime(
                app,
                id,
                AppRuntimePatch {
                    status: Some(outcome.status),
                    message: Some(outcome.message.clone()),
                    credits: Some(outcome.credits.or(current.credits)),
                    ..Default::default()
                },
            );
            state
                .logger
                .warn(format!("{name}：{}", outcome.message), Some(id));
        }
        RunStatus::Inactive => {
            write_runtime(
                app,
                id,
                AppRuntimePatch {
                    status: Some(RunStatus::Inactive),
                    message: Some(outcome.message.clone()),
                    credits: Some(outcome.credits.or(current.credits)),
                    today_checked_in: Some(Some(false)),
                    probe_date: Some(Some(today)),
                    ..Default::default()
                },
            );
            state
                .logger
                .log(LogLevel::Info, Some(id), format!("{name}：{}", outcome.message));
        }
        RunStatus::Failed => {
            let will_retry = attempts < MAX_ATTEMPTS;
            let suffix = if will_retry {
                format!("，10 分钟后第 {} 次尝试", attempts + 1)
            } else {
                "，今日不再重试".to_string()
            };
            write_runtime(
                app,
                id,
                AppRuntimePatch {
                    status: Some(RunStatus::Failed),
                    message: Some(format!("{}{}", outcome.message, suffix)),
                    attempts: Some(attempts),
                    last_attempt_date: Some(Some(today)),
                    last_attempt_at: Some(Some(now_iso())),
                    ..Default::default()
                },
            );
            state.logger.error(
                format!("{name}：{}{}", outcome.message, suffix),
                Some(id),
            );
        }
        _ => {
            write_runtime(
                app,
                id,
                AppRuntimePatch {
                    status: Some(RunStatus::Idle),
                    message: Some(outcome.message.clone()),
                    today_checked_in: Some(Some(false)),
                    ..Default::default()
                },
            );
            state
                .logger
                .log(LogLevel::Info, Some(id), format!("{name}：{}", outcome.message));
        }
    }
    emit_state(app);
}

fn apply_probe(app: &AppHandle, id: AppId, probe: ProbeResult) {
    apply_probe_inner(app, id, probe);
    crate::attention::sync(app);
}

fn apply_probe_inner(app: &AppHandle, id: AppId, probe: ProbeResult) {
    let state = app.state::<AppState>();
    let name = app_meta(id).name;
    let today = date_key(id);
    let current = runtime_of(app, id);

    if current.status == RunStatus::Running {
        return;
    }
    if current.status == RunStatus::Cancelled
        && current.last_attempt_date.as_deref() == Some(today.as_str())
        && !probe.checked_in
    {
        return;
    }

    if probe.checked_in {
        let first = current.last_success_date.as_deref() != Some(today.as_str());
        write_runtime(
            app,
            id,
            AppRuntimePatch {
                status: Some(RunStatus::Already),
                message: Some(if probe.message.is_empty() {
                    "今日已签到".into()
                } else {
                    probe.message.clone()
                }),
                credits: Some(probe.credits.or(current.credits)),
                today_checked_in: Some(Some(true)),
                probe_date: Some(Some(today.clone())),
                last_success_date: Some(Some(today)),
                last_success_at: Some(Some(if first || current.last_success_at.is_none() {
                    now_iso()
                } else {
                    current.last_success_at.clone().unwrap_or_else(now_iso)
                })),
                ..Default::default()
            },
        );
        state.logger.log(
            LogLevel::Info,
            Some(id),
            format!(
                "{name}：{}",
                if probe.message.is_empty() {
                    "今日已签到"
                } else {
                    probe.message.as_str()
                }
            ),
        );
        return;
    }

    if current.last_success_date.as_deref() == Some(today.as_str()) {
        return;
    }

    match probe.status {
        RunStatus::Failed => {
            write_runtime(
                app,
                id,
                AppRuntimePatch {
                    status: Some(RunStatus::Failed),
                    message: Some(probe.message.clone()),
                    today_checked_in: Some(Some(false)),
                    probe_date: Some(Some(today)),
                    ..Default::default()
                },
            );
            state.logger.warn(
                format!("{name}：状态检测失败：{}", probe.message),
                Some(id),
            );
        }
        RunStatus::Inactive => {
            write_runtime(
                app,
                id,
                AppRuntimePatch {
                    status: Some(RunStatus::Inactive),
                    message: Some(probe.message.clone()),
                    today_checked_in: Some(Some(false)),
                    probe_date: Some(Some(today)),
                    ..Default::default()
                },
            );
            state
                .logger
                .log(LogLevel::Info, Some(id), format!("{name}：{}", probe.message));
        }
        RunStatus::NeedsSetup | RunStatus::NeedsAuth | RunStatus::Unavailable => {
            write_runtime(
                app,
                id,
                AppRuntimePatch {
                    status: Some(probe.status),
                    message: Some(probe.message.clone()),
                    today_checked_in: Some(Some(false)),
                    probe_date: Some(Some(today)),
                    ..Default::default()
                },
            );
            state
                .logger
                .warn(format!("{name}：{}", probe.message), Some(id));
        }
        _ => {
            write_runtime(
                app,
                id,
                AppRuntimePatch {
                    status: Some(RunStatus::Idle),
                    message: Some("今日待签到".into()),
                    today_checked_in: Some(Some(false)),
                    probe_date: Some(Some(today)),
                    ..Default::default()
                },
            );
            state
                .logger
                .log(LogLevel::Info, Some(id), format!("{name}：今日待签到"));
        }
    }
}

fn build_popup_result(items: Vec<PopupResultItem>) -> PopupResult {
    let mut done = 0;
    let mut inactive = 0;
    let mut skipped = 0;
    let mut failed = 0;
    for item in &items {
        match item.status {
            RunStatus::Success | RunStatus::Already => done += 1,
            RunStatus::Inactive => inactive += 1,
            RunStatus::Unavailable | RunStatus::Cancelled => skipped += 1,
            _ => failed += 1,
        }
    }
    let tone = if failed > 0 {
        PopupTone::Error
    } else if inactive > 0 || skipped > 0 {
        PopupTone::Notice
    } else {
        PopupTone::Success
    };
    let summary = match tone {
        PopupTone::Success => "全部程序签到完成".to_string(),
        PopupTone::Notice if done > 0 => {
            format!("{done} 个签到完成，{} 个暂不可签", inactive + skipped)
        }
        PopupTone::Notice if inactive > 0 && skipped == 0 => {
            "当前不在活动时间，今日暂无需签到".to_string()
        }
        PopupTone::Notice => "暂无可签到的程序".to_string(),
        PopupTone::Error => format!("{done} 个完成，{failed} 个未完成"),
    };
    PopupResult {
        tone,
        summary,
        items,
    }
}

fn roll_date(app: &AppHandle) {
    let state = app.state::<AppState>();
    let today = local_date_key();
    let changed = state
        .today
        .lock()
        .map(|mut current| {
            if *current == today {
                false
            } else {
                *current = today.clone();
                true
            }
        })
        .unwrap_or(false);
    if changed {
        if let Ok(mut store) = state.store.lock() {
            store.normalize_today();
        }
        state.logger.info("日期已更新，签到状态已重置");
        emit_state(app);
    }
}

fn active_app_ids(app: &AppHandle) -> Vec<AppId> {
    let config = current_config(app);
    visible_app_ids(&config.settings)
}

fn consume_boot_immediate(app: &AppHandle, due: &[AppId]) {
    let state = app.state::<AppState>();
    if let Ok(mut guard) = state.boot_immediate.lock() {
        if let Some((_, ids)) = guard.as_mut() {
            ids.retain(|id| !due.contains(id));
        }
    };
    if let Ok(mut store) = state.store.lock() {
        let mut changed = false;
        for id in due {
            let pending = store
                .config
                .runtime
                .get(id)
                .map(|runtime| runtime.boot_pending)
                .unwrap_or(false);
            if pending {
                store.update_runtime(
                    *id,
                    AppRuntimePatch {
                        boot_pending: Some(false),
                        ..Default::default()
                    },
                );
                changed = true;
            }
        }
        drop(store);
        if changed {
            emit_state(app);
        }
    };
}

fn due_apps(app: &AppHandle) -> Vec<AppId> {
    let config = current_config(app);
    if !config.settings.master_enabled {
        return Vec::new();
    }
    let boot_overdue = if config.settings.boot_checkin {
        Vec::new()
    } else {
        app.state::<AppState>()
            .boot_overdue
            .lock()
            .map(|ids| ids.clone())
            .unwrap_or_default()
    };
    let boot_immediate = {
        let state = app.state::<AppState>();
        let today = local_date_key();
        let locked = state.boot_immediate.lock();
        match locked {
            Ok(guard) => guard
                .clone()
                .filter(|(date, _)| *date == today)
                .map(|(_, ids)| ids)
                .unwrap_or_default(),
            Err(_) => Vec::new(),
        }
    };
    // 开机立即签到需要联网：等待网络检测完成且在线后再触发，断网时不消耗这次机会。
    let network_ready = {
        let state = app.state::<AppState>();
        let online = state
            .network_online
            .load(std::sync::atomic::Ordering::Relaxed);
        let checked = state
            .network_checked_at
            .lock()
            .map(|value| value.is_some())
            .unwrap_or(false);
        online && checked
    };
    visible_app_ids(&config.settings)
        .into_iter()
        .filter(|id| {
            let Some(app_config) = config.apps.get(id) else {
                return false;
            };
            if !app_config.enabled {
                return false;
            }
            if done_today(&config, *id) {
                return false;
            }
            let attempted_today = config
                .runtime
                .get(id)
                .map(|runtime| runtime.last_attempt_date.as_deref() == Some(date_key(*id).as_str()))
                .unwrap_or(false);
            if boot_immediate.contains(id)
                && config.runtime.get(id).is_some_and(|runtime| runtime.boot_pending)
                && !attempted_today
            {
                return network_ready;
            }
            if !is_time_reached(&schedule_time(&config, *id)) {
                return false;
            }
            if boot_overdue.contains(id) {
                return false;
            }
            !settled_today(&config, *id)
        })
        .collect()
}

fn schedule_time(config: &ConfigFile, id: AppId) -> String {
    config
        .apps
        .get(&id)
        .map(|app| {
            if app.use_custom_time {
                app.time.clone()
            } else {
                config.settings.default_time.clone()
            }
        })
        .unwrap_or_else(|| config.settings.default_time.clone())
}

fn reset_hour(id: AppId) -> u32 {
    match id {
        AppId::Qoder | AppId::QoderCn => 10,
        _ => 0,
    }
}

fn date_key(id: AppId) -> String {
    checkin_date_key(reset_hour(id))
}

fn attempts_for(app: &AppHandle, id: AppId) -> u32 {
    let config = current_config(app);
    config
        .runtime
        .get(&id)
        .filter(|runtime| runtime.last_attempt_date.as_deref() == Some(date_key(id).as_str()))
        .map(|runtime| runtime.attempts)
        .unwrap_or(0)
}

fn done_today(config: &ConfigFile, id: AppId) -> bool {
    let today = date_key(id);
    config
        .runtime
        .get(&id)
        .map(|runtime| {
            runtime.last_success_date.as_deref() == Some(today.as_str())
                || (runtime.probe_date.as_deref() == Some(today.as_str())
                    && runtime.today_checked_in == Some(true))
        })
        .unwrap_or(false)
}

fn settled_today(config: &ConfigFile, id: AppId) -> bool {
    let today = date_key(id);
    let Some(runtime) = config.runtime.get(&id) else {
        return false;
    };
    if runtime.last_attempt_date.as_deref() != Some(today.as_str()) {
        return false;
    }
    if runtime.status == RunStatus::Cancelled {
        return true;
    }
    if matches!(
        runtime.status,
        RunStatus::NeedsSetup
            | RunStatus::NeedsAuth
            | RunStatus::Unavailable
            | RunStatus::Inactive
    ) {
        return true;
    }
    if runtime.status == RunStatus::Failed {
        if runtime.attempts >= MAX_ATTEMPTS {
            return true;
        }
        let last = runtime
            .last_attempt_at
            .as_deref()
            .and_then(|value| chrono::DateTime::parse_from_rfc3339(value).ok())
            .map(|date| date.timestamp_millis())
            .unwrap_or(0);
        return chrono::Utc::now().timestamp_millis() - last < RETRY.as_millis() as i64;
    }
    false
}

fn current_config(app: &AppHandle) -> ConfigFile {
    app.state::<AppState>().config_snapshot()
}

fn runtime_of(app: &AppHandle, id: AppId) -> crate::models::AppRuntime {
    current_config(app)
        .runtime
        .get(&id)
        .cloned()
        .unwrap_or_else(|| RunStatus::default_runtime())
}

fn context_for(app: &AppHandle, id: AppId) -> AdapterContext {
    let state = app.state::<AppState>();
    let (_, contexts) = state.contexts();
    contexts
        .into_iter()
        .find(|(app_id, _)| *app_id == id)
        .map(|(_, context)| context)
        .unwrap_or_default()
}

fn readiness_for(app: &AppHandle, id: AppId) -> Readiness {
    let state = app.state::<AppState>();
    let (_, contexts) = state.contexts();
    let context = contexts
        .into_iter()
        .find(|(app_id, _)| *app_id == id)
        .map(|(_, context)| context)
        .unwrap_or_default();
    checkin::adapter_for(id).readiness(&context)
}

fn readiness_status(id: AppId) -> RunStatus {
    match id {
        AppId::Qoder | AppId::QoderCn | AppId::Doubao => RunStatus::NeedsSetup,
        _ => RunStatus::NeedsAuth,
    }
}

fn write_runtime(app: &AppHandle, id: AppId, patch: AppRuntimePatch) {
    let state = app.state::<AppState>();
    if let Ok(mut store) = state.store.lock() {
        store.update_runtime(id, patch);
    };
}

fn emit_state(app: &AppHandle) {
    let state = app.state::<AppState>();
    let _ = app.emit("state:update", state.bootstrap());
}

#[allow(dead_code)]
fn _contexts_map(app: &AppHandle) -> HashMap<AppId, AdapterContext> {
    app.state::<AppState>()
        .contexts()
        .1
        .into_iter()
        .collect()
}
