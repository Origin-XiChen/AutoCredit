use std::fs;
use std::time::{Duration, Instant};

use futures_util::StreamExt;
use serde_json::Value;
use tauri::{AppHandle, Emitter, Manager};
use tauri_plugin_dialog::DialogExt;
use tauri_plugin_opener::OpenerExt;
use tauri_plugin_updater::UpdaterExt;

use crate::attention::AttentionData;
use crate::checkin::minimax_auth;
use crate::checkin::{adapter_for, AdapterContext};
use crate::models::{
    app_meta, now_iso, visible_app_ids, AppConfig, AppId, BootstrapState, DetectResult,
    GlobalSettings, LocateResult, LogEntry, PopupData, RunStatus, SavePatResult, UpdateMirror,
    UpdatePhase, UpdateStatus,
};
use crate::scheduler;
use crate::state::AppState;
use crate::store::AppRuntimePatch;

#[tauri::command]
pub fn state_get(app: AppHandle) -> BootstrapState {
    app.state::<AppState>().bootstrap()
}

#[tauri::command]
pub async fn master_set(app: AppHandle, enabled: bool) {
    let state = app.state::<AppState>();
    if let Ok(mut store) = state.store.lock() {
        store.update_settings(serde_json::json!({ "masterEnabled": enabled }));
    }
    state
        .logger
        .info(if enabled { "自动签到已开启" } else { "自动签到已暂停" });
    crate::tray::refresh(&app);
    emit_state(&app);
    if enabled {
        tauri::async_runtime::spawn(async move {
            scheduler::tick(&app).await;
        });
    }
}

#[tauri::command]
pub async fn settings_update(app: AppHandle, patch: Value) {
    let state = app.state::<AppState>();
    let developer_mode = patch
        .get("developerMode")
        .and_then(Value::as_bool);
    let allow_prerelease = patch
        .get("allowPrerelease")
        .and_then(Value::as_bool);
    let auto_launch = patch.get("autoLaunch").and_then(Value::as_bool);
    let master_enabled = patch.get("masterEnabled").and_then(Value::as_bool);

    if let Ok(mut store) = state.store.lock() {
        store.update_settings(patch.clone());
        if developer_mode == Some(false) {
            store.update_settings(serde_json::json!({ "doubaoSilent": false }));
        }
        // 开发者模式关闭时禁止保留或开启豆包静默签到。
        if !store.settings().developer_mode && store.settings().doubao_silent {
            store.update_settings(serde_json::json!({ "doubaoSilent": false }));
        }
        if developer_mode == Some(false) && store.app(AppId::Doubao).enabled {
            store.update_app(AppId::Doubao, serde_json::json!({ "enabled": false }));
            state
                .logger
                .info("开发者模式已关闭，豆包签到已停用");
        }
    }

    if let Some(enabled) = auto_launch {
        set_autostart(&app, enabled);
    }
    if let Some(enabled) = allow_prerelease {
        state.logger.info(if enabled {
            "已开启接收 dev 版本更新"
        } else {
            "已关闭接收 dev 版本更新"
        });
    }
    if let Some(enabled) = master_enabled {
        state
            .logger
            .info(if enabled { "自动签到已开启" } else { "自动签到已暂停" });
    }

    state.logger.info("设置已更新");
    crate::tray::refresh(&app);
    emit_state(&app);
    crate::attention::sync(&app);
    if master_enabled != Some(false) {
        tauri::async_runtime::spawn(async move {
            scheduler::tick(&app).await;
        });
    }
}

#[tauri::command]
pub async fn app_update(app: AppHandle, id: String, patch: Value) {
    let Some(id) = AppId::parse(&id) else {
        return;
    };
    let state = app.state::<AppState>();
    let enable = patch.get("enabled").and_then(Value::as_bool);
    if id == AppId::Doubao && enable == Some(true) {
        let developer_mode = state
            .store
            .lock()
            .map(|store| store.settings().developer_mode)
            .unwrap_or(false);
        if !developer_mode {
            state
                .logger
                .warn("豆包签到属于实验功能，请先在设置中开启开发者模式", Some(id));
            return;
        }
    }

    if let Ok(mut store) = state.store.lock() {
        store.update_app(id, patch.clone());
    }

    if let Some(enabled) = enable {
        state.logger.info_app(
            format!(
                "{} 签到已{}",
                app_meta(id).name,
                if enabled { "启用" } else { "关闭" }
            ),
            id,
        );
    }
    if let Some(custom) = patch.get("useCustomTime").and_then(Value::as_bool) {
        state.logger.info_app(
            format!(
                "{} 独立签到时间已{}",
                app_meta(id).name,
                if custom { "开启" } else { "关闭" }
            ),
            id,
        );
    }
    crate::attention::sync(&app);
    emit_state(&app);
}

#[tauri::command]
pub async fn pat_save(app: AppHandle, id: String, pat: String) -> SavePatResult {
    let Some(id) = AppId::parse(&id) else {
        return SavePatResult {
            ok: false,
            message: "未知程序".into(),
        };
    };
    if id != AppId::Qoder && id != AppId::QoderCn {
        return SavePatResult {
            ok: false,
            message: "该程序不需要手动令牌".into(),
        };
    }
    if pat.trim().is_empty() {
        return SavePatResult {
            ok: false,
            message: "请先粘贴个人访问令牌".into(),
        };
    }

    let state = app.state::<AppState>();
    let result = match state.store.lock() {
        Ok(mut store) => store.set_pat(id, pat.trim().to_string()),
        Err(_) => Err("无法保存令牌".to_string()),
    };
    if result.is_err() {
        return SavePatResult {
            ok: false,
            message: result.err().unwrap_or_else(|| "无法保存令牌".into()),
        };
    }

    if let Ok(mut store) = state.store.lock() {
        store.update_runtime(
            id,
            AppRuntimePatch {
                status: Some(RunStatus::Idle),
                message: Some("正在验证令牌…".into()),
                today_checked_in: Some(Some(false)),
                probe_date: Some(None),
                last_attempt_date: Some(None),
                last_attempt_at: Some(None),
                attempts: Some(0),
                ..Default::default()
            },
        );
    }
    state
        .logger
        .info_app(format!("{} 个人访问令牌已保存", app_meta(id).name), id);
    emit_state(&app);

    let context = context_for(&app, id);
    let result = adapter_for(id).detect(context).await;
    if let Ok(mut store) = state.store.lock() {
        store.update_runtime(
            id,
            AppRuntimePatch {
                status: Some(if result.ok {
                    RunStatus::Idle
                } else {
                    RunStatus::NeedsAuth
                }),
                message: Some(if result.ok {
                    "令牌有效，等待签到".into()
                } else {
                    result.message.clone()
                }),
                user_label: Some(result.user_label.clone()),
                ..Default::default()
            },
        );
    }
    let ok = result.ok;
    let message = result.message.clone();
    if ok {
        state
            .logger
            .success(format!("{}：{}", app_meta(id).name, message), id);
    } else {
        state
            .logger
            .warn(format!("{}：{}", app_meta(id).name, message), Some(id));
    }
    emit_state(&app);
    crate::attention::sync(&app);

    if ok {
        let app_handle = app.clone();
        tauri::async_runtime::spawn(async move {
            scheduler::probe_all(&app_handle, Some(vec![id])).await;
            scheduler::tick(&app_handle).await;
        });
    }
    SavePatResult { ok, message }
}

#[tauri::command]
pub fn pat_clear(app: AppHandle, id: String) {
    let Some(id) = AppId::parse(&id) else {
        return;
    };
    if id != AppId::Qoder && id != AppId::QoderCn {
        return;
    }
    let state = app.state::<AppState>();
    if let Ok(mut store) = state.store.lock() {
        let _ = store.clear_pat(id);
        store.update_runtime(
            id,
            AppRuntimePatch {
                status: Some(RunStatus::NeedsSetup),
                message: Some("尚未保存个人访问令牌".into()),
                user_label: Some(None),
                today_checked_in: Some(Some(false)),
                ..Default::default()
            },
        );
    }
    state
        .logger
        .info_app(format!("已清除 {} 个人访问令牌", app_meta(id).name), id);
    emit_state(&app);
    crate::attention::sync(&app);
}

#[tauri::command]
pub async fn app_detect(app: AppHandle, id: String) -> DetectResult {
    let Some(id) = AppId::parse(&id) else {
        return DetectResult {
            ok: false,
            message: "未知程序".into(),
            user_label: None,
        };
    };
    let context = context_for(&app, id);
    let result = adapter_for(id).detect(context).await;
    let state = app.state::<AppState>();

    if result.ok {
        if let Ok(mut store) = state.store.lock() {
            let status = store.runtime(id).status;
            if status == RunStatus::NeedsAuth || status == RunStatus::NeedsSetup {
                store.update_runtime(
                    id,
                    AppRuntimePatch {
                        status: Some(RunStatus::Idle),
                        message: Some("连接正常，等待签到".into()),
                        user_label: Some(result.user_label.clone()),
                        ..Default::default()
                    },
                );
            }
        }
        state
            .logger
            .success(format!("{}：{}", app_meta(id).name, result.message), id);
    } else {
        state.logger.warn(
            format!("{}：{}", app_meta(id).name, result.message),
            Some(id),
        );
    }
    emit_state(&app);
    crate::attention::sync(&app);
    result
}

#[tauri::command]
pub fn app_locate(app: AppHandle, id: String) -> LocateResult {
    let Some(id) = AppId::parse(&id) else {
        return LocateResult {
            ok: false,
            message: "未知程序".into(),
            data_path: None,
            exe_path: None,
        };
    };
    let context = context_for(&app, id);
    let result = adapter_for(id)
        .locate(&context)
        .unwrap_or(LocateResult {
            ok: false,
            message: "该程序无需配置路径".into(),
            data_path: None,
            exe_path: None,
        });
    app.state::<AppState>()
        .logger
        .info_app(format!("{}路径自动搜索：{}", app_meta(id).name, result.message), id);
    result
}

#[tauri::command]
pub fn path_pick(app: AppHandle, kind: String) -> Option<String> {
    let dialog = app.dialog().file();
    let picked = if kind == "file" {
        dialog.blocking_pick_file()
    } else {
        dialog.blocking_pick_folder()
    };
    picked
        .and_then(|path| path.into_path().ok())
        .map(|path| path.to_string_lossy().to_string())
}

#[tauri::command]
pub fn minimax_auth_status() -> minimax_auth::AuthStatus {
    minimax_auth::auth_status()
}

#[tauri::command]
pub async fn minimax_auth_start(app: AppHandle) -> Result<minimax_auth::AuthStart, String> {
    let start = minimax_auth::start_device_auth().await?;
    let _ = app
        .opener()
        .open_url(start.verification_uri_complete.clone(), None::<&str>);
    app.state::<AppState>()
        .logger
        .info("已发起 MiniMax Code 独立授权，请在浏览器中确认设备码");
    Ok(start)
}

#[tauri::command]
pub async fn minimax_auth_poll(app: AppHandle) -> Result<minimax_auth::AuthPoll, String> {
    let poll = minimax_auth::poll_device_auth().await?;
    if matches!(poll.state, minimax_auth::PollState::Authorized) {
        let state = app.state::<AppState>();
        if let Ok(mut store) = state.store.lock() {
            store.update_runtime(
                AppId::Minimax,
                AppRuntimePatch {
                    status: Some(RunStatus::Idle),
                    message: Some("独立授权已生效，签到前自动续期".into()),
                    today_checked_in: Some(Some(false)),
                    probe_date: Some(None),
                    last_attempt_date: Some(None),
                    last_attempt_at: Some(None),
                    attempts: Some(0),
                    ..Default::default()
                },
            );
        }
        state.logger.info("MiniMax Code 独立授权成功");
        emit_state(&app);
        crate::attention::sync(&app);
        let handle = app.clone();
        tauri::async_runtime::spawn(async move {
            scheduler::probe_all(&handle, Some(vec![AppId::Minimax])).await;
            scheduler::tick(&handle).await;
        });
    }
    Ok(poll)
}

#[tauri::command]
pub fn minimax_auth_cancel() {
    minimax_auth::cancel_device_auth();
}

#[tauri::command]
pub fn minimax_auth_clear(app: AppHandle) {
    minimax_auth::clear_token();
    let state = app.state::<AppState>();
    if let Ok(mut store) = state.store.lock() {
        store.update_runtime(
            AppId::Minimax,
            AppRuntimePatch {
                status: Some(RunStatus::Idle),
                message: Some("已撤销独立授权，将使用本机客户端登录态".into()),
                user_label: Some(None),
                ..Default::default()
            },
        );
    }
    state.logger.info("已撤销 MiniMax Code 独立授权");
    emit_state(&app);
    crate::attention::sync(&app);
}

#[tauri::command]
pub async fn probe_all(app: AppHandle) {
    scheduler::probe_all(&app, None).await;
}

#[tauri::command]
pub async fn run_now(app: AppHandle, ids: Option<Vec<String>>) {
    let ids = ids.map(|values| {
        values
            .into_iter()
            .filter_map(|value| AppId::parse(&value))
            .collect::<Vec<_>>()
    });
    scheduler::run_now(&app, ids).await;
}

#[tauri::command]
pub fn logs_get(app: AppHandle) -> Vec<LogEntry> {
    app.state::<AppState>().logger.entries()
}

#[tauri::command]
pub fn logs_clear(app: AppHandle) {
    let state = app.state::<AppState>();
    state.logger.clear();
    emit_state(&app);
}

#[tauri::command]
pub fn logs_export(app: AppHandle) -> Option<String> {
    let file_name = format!(
        "AutoCredit-日志-{}.txt",
        chrono::Local::now().format("%Y-%m-%d")
    );
    let picked = app
        .dialog()
        .file()
        .set_file_name(&file_name)
        .add_filter("文本文件", &["txt"])
        .blocking_save_file()?;
    let path = picked.into_path().ok()?;
    let state = app.state::<AppState>();
    fs::write(&path, state.logger.export_text()).ok()?;
    Some(path.to_string_lossy().to_string())
}

#[tauri::command]
pub fn popup_data(app: AppHandle) -> Option<PopupData> {
    app.state::<AppState>().popup.data()
}

#[tauri::command]
pub fn doubao_restart_answer(app: AppHandle, accept: bool) {
    let state = app.state::<AppState>();
    state.prompt.answer(accept);
}

#[tauri::command]
pub fn popup_cancel(app: AppHandle) {
    app.state::<AppState>().popup.cancel();
}

#[tauri::command]
pub fn attention_data(app: AppHandle) -> Option<AttentionData> {
    app.state::<AppState>().attention.data()
}

#[tauri::command]
pub fn attention_dismiss(app: AppHandle) {
    crate::attention::dismiss(&app);
}

#[tauri::command]
pub fn attention_open(app: AppHandle, id: String) {
    if let Some(id) = AppId::parse(&id) {
        crate::attention::open_app(&app, id);
    }
}

#[tauri::command]
pub fn open_external(app: AppHandle, url: String) {
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return;
    }
    let _ = app.opener().open_url(url, None::<&str>);
}

#[tauri::command]
pub fn open_path(app: AppHandle, path: String) {
    let _ = app.opener().open_path(path, None::<&str>);
}

#[tauri::command]
pub fn window_minimize(app: AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.minimize();
    }
}

#[tauri::command]
pub fn window_maximize(app: AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        if window.is_maximized().unwrap_or(false) {
            let _ = window.unmaximize();
        } else {
            let _ = window.maximize();
        }
    }
}

#[tauri::command]
pub fn window_close(app: AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.close();
    }
}

#[derive(Clone, Copy)]
struct MirrorDef {
    id: &'static str,
    label: &'static str,
    prefix: Option<&'static str>,
}

const MIRRORS: &[MirrorDef] = &[
    MirrorDef {
        id: "github",
        label: "GitHub 直连",
        prefix: None,
    },
    MirrorDef {
        id: "ghproxy",
        label: "ghproxy.net",
        prefix: Some("https://ghproxy.net/"),
    },
    MirrorDef {
        id: "ghfast",
        label: "ghfast.top",
        prefix: Some("https://ghfast.top/"),
    },
    MirrorDef {
        id: "ghproxycc",
        label: "ghproxy.cc",
        prefix: Some("https://ghproxy.cc/"),
    },
    MirrorDef {
        id: "ghproxycom",
        label: "gh-proxy.com",
        prefix: Some("https://gh-proxy.com/"),
    },
    MirrorDef {
        id: "ghproxyorg",
        label: "gh-proxy.org",
        prefix: Some("https://gh-proxy.org/"),
    },
    MirrorDef {
        id: "moeyy",
        label: "github.moeyy.xyz",
        prefix: Some("https://github.moeyy.xyz/"),
    },
    MirrorDef {
        id: "llkk",
        label: "gh.llkk.cc",
        prefix: Some("https://gh.llkk.cc/"),
    },
];

fn mirror_url(base: &str, mirror: &MirrorDef) -> String {
    match mirror.prefix {
        Some(prefix) => format!("{prefix}{base}"),
        None => base.to_string(),
    }
}

fn emit_update_error(
    app: &AppHandle,
    version: Option<String>,
    notes: Option<String>,
    message: String,
) {
    let _ = app.emit(
        "update:status",
        UpdateStatus {
            phase: UpdatePhase::Error,
            message,
            version,
            notes,
            progress: None,
        },
    );
}

fn update_failure(app: &AppHandle, version: &str, notes: &Option<String>, message: String) -> String {
    emit_update_error(app, Some(version.to_string()), notes.clone(), message.clone());
    message
}

async fn check_update_endpoint(
    app: &AppHandle,
    endpoint: &str,
) -> Result<Option<tauri_plugin_updater::Update>, String> {
    let url = tauri::Url::parse(endpoint).map_err(|error| error.to_string())?;
    let updater = app
        .updater_builder()
        .endpoints(vec![url])
        .map_err(|error| error.to_string())?
        .timeout(Duration::from_secs(20))
        .build()
        .map_err(|error| error.to_string())?;
    updater.check().await.map_err(|error| error.to_string())
}

fn extract_latest_tag(atom: &str) -> Option<String> {
    let entry = &atom[atom.find("<entry>")?..];
    let entry = entry
        .find("</entry>")
        .map(|end| &entry[..end])
        .unwrap_or(entry);
    let marker = "/releases/tag/";
    let index = entry.find(marker)? + marker.len();
    let rest = &entry[index..];
    let end = rest
        .find(|ch: char| ch == '"' || ch == '\'' || ch == '<' || ch.is_whitespace())
        .unwrap_or(rest.len());
    let tag = &rest[..end];
    if !tag.is_empty()
        && tag
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '.' | '-' | '_'))
    {
        Some(tag.to_string())
    } else {
        None
    }
}

async fn fetch_atom_tag(client: &reqwest::Client, url: String) -> Result<String, ()> {
    let response = client.get(url).send().await.map_err(|_| ())?;
    if !response.status().is_success() {
        return Err(());
    }
    let text = response.text().await.map_err(|_| ())?;
    extract_latest_tag(&text).ok_or(())
}

/// 通过 releases.atom 获取最新发布的标签（包含预发布版本）。
async fn latest_release_tag() -> Option<String> {
    let client = reqwest::Client::builder()
        .user_agent("AutoCredit")
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(8))
        .build()
        .ok()?;
    let base = "https://github.com/Origin-XiChen/AutoCredit/releases.atom";
    let mut urls = vec![base.to_string()];
    urls.extend(
        MIRRORS
            .iter()
            .filter_map(|mirror| mirror.prefix)
            .map(|prefix| format!("{prefix}{base}")),
    );
    let futures = urls.into_iter().map(|url| {
        let client = client.clone();
        Box::pin(async move { fetch_atom_tag(&client, url).await })
    });
    futures_util::future::select_ok(futures)
        .await
        .ok()
        .map(|(tag, _)| tag)
}

/// 优先直连 GitHub，失败时并行尝试镜像，取最先成功的结果。
async fn check_for_update(
    app: &AppHandle,
    allow_prerelease: bool,
) -> Result<Option<tauri_plugin_updater::Update>, String> {
    if allow_prerelease {
        if let Some(tag) = latest_release_tag().await {
            let base = format!(
                "https://github.com/Origin-XiChen/AutoCredit/releases/download/{tag}/latest.json"
            );
            let endpoints = std::iter::once(base.clone())
                .chain(
                    MIRRORS
                        .iter()
                        .filter_map(|mirror| mirror.prefix)
                        .map(|prefix| format!("{prefix}{base}")),
                )
                .collect::<Vec<_>>();
            let futures = endpoints.into_iter().map(|endpoint| {
                let app = app.clone();
                Box::pin(async move { check_update_endpoint(&app, &endpoint).await })
            });
            if let Ok((result, _)) = futures_util::future::select_ok(futures).await {
                if result.is_some() {
                    return Ok(result);
                }
            }
        }
    }
    let default_check = app
        .updater_builder()
        .timeout(Duration::from_secs(8))
        .build()
        .map_err(|error| format!("更新器不可用：{error}"))?
        .check()
        .await;
    let last_error = match default_check {
        Ok(result) => return Ok(result),
        Err(error) => error.to_string(),
    };

    let base = "https://github.com/Origin-XiChen/AutoCredit/releases/latest/download/latest.json";
    let futures = MIRRORS
        .iter()
        .filter_map(|mirror| mirror.prefix)
        .map(|prefix| {
            let app = app.clone();
            let endpoint = format!("{prefix}{base}");
            Box::pin(async move { check_update_endpoint(&app, &endpoint).await })
        });
    match futures_util::future::select_ok(futures).await {
        Ok((result, _)) => Ok(result),
        Err(_) => Err(last_error),
    }
}

#[tauri::command]
pub async fn release_notes(version: String) -> Result<String, String> {
    let url = format!(
        "https://api.github.com/repos/Origin-XiChen/AutoCredit/releases/tags/v{version}"
    );
    let client = reqwest::Client::builder()
        .user_agent("AutoCredit")
        .timeout(Duration::from_secs(6))
        .build()
        .map_err(|error| format!("公告请求失败：{error}"))?;
    let response = client
        .get(url)
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(|error| format!("公告请求失败：{error}"))?;
    if !response.status().is_success() {
        return Err(format!("GitHub 返回 {}", response.status()));
    }
    let value: Value = response
        .json()
        .await
        .map_err(|error| format!("公告解析失败：{error}"))?;
    value
        .get("body")
        .and_then(|body| body.as_str())
        .map(str::to_string)
        .filter(|body| !body.trim().is_empty())
        .ok_or_else(|| "公告内容为空".to_string())
}

/// 并行测试所有镜像的延迟和下载速度，返回按固定顺序排列的结果。
#[tauri::command]
pub async fn update_mirrors(app: AppHandle) -> Result<Vec<UpdateMirror>, String> {
    let base = {
        let state = app.state::<AppState>();
        let guard = state
            .update
            .lock()
            .map_err(|_| "更新状态不可用".to_string())?;
        guard
            .as_ref()
            .map(|update| update.download_url.to_string())
            .ok_or_else(|| "没有可用的更新".to_string())?
    };
    let client = reqwest::Client::builder()
        .user_agent("AutoCredit")
        .connect_timeout(Duration::from_secs(8))
        .read_timeout(Duration::from_secs(15))
        .timeout(Duration::from_secs(20))
        .no_gzip()
        .build()
        .map_err(|error| format!("镜像测速失败：{error}"))?;

    let mut results = futures_util::future::join_all(MIRRORS.iter().map(|mirror| {
        let client = client.clone();
        let base = base.clone();
        async move {
            let url = mirror_url(&base, mirror);
            let start = Instant::now();
            let mut latency_ms = 0u64;
            let mut speed_kbps = 0.0;
            let mut error = None;
            // 与真实下载保持一致，不带 Range；只读取前 128 KB 用于估算速度。
            match client
                .get(&url)
                .header(reqwest::header::ACCEPT_ENCODING, "identity")
                .send()
                .await
            {
                Ok(response) => {
                    let status = response.status();
                    if !status.is_success() {
                        error = Some(format!("HTTP {}", status.as_u16()));
                    } else {
                        let content_type = response
                            .headers()
                            .get(reqwest::header::CONTENT_TYPE)
                            .and_then(|value| value.to_str().ok())
                            .unwrap_or("")
                            .to_string();
                        let content_length = response
                            .headers()
                            .get(reqwest::header::CONTENT_LENGTH)
                            .and_then(|value| value.to_str().ok())
                            .and_then(|value| value.parse::<u64>().ok());
                        if content_type.starts_with("text/html") {
                            error = Some("镜像返回网页而不是安装包".to_string());
                        } else if let Some(total) = content_length {
                            if total > 0 && total < 1_000_000 {
                                error = Some("镜像文件大小异常".to_string());
                            }
                        }
                        let mut stream = response.bytes_stream();
                        let mut received = 0usize;
                        while let Some(chunk) = stream.next().await {
                            match chunk {
                                Ok(chunk) => {
                                    if latency_ms == 0 {
                                        latency_ms = start.elapsed().as_millis() as u64;
                                    }
                                    received += chunk.len();
                                    if received >= 131_072 {
                                        break;
                                    }
                                }
                                Err(err) => {
                                    error = Some(format!("读取失败：{err}"));
                                    break;
                                }
                            }
                        }
                        if received == 0 && error.is_none() {
                            error = Some("镜像没有返回数据".to_string());
                        }
                        let elapsed = start.elapsed().as_secs_f64().max(0.001);
                        speed_kbps = received as f64 / elapsed / 1024.0;
                        if latency_ms == 0 {
                            latency_ms = (elapsed * 1000.0) as u64;
                        }
                    }
                }
                Err(err) => error = Some(format!("连接失败：{err}")),
            }
            UpdateMirror {
                id: mirror.id.to_string(),
                label: mirror.label.to_string(),
                url,
                ok: error.is_none(),
                latency_ms,
                speed_kbps,
                error,
            }
        }
    }))
    .await;
    // 可用镜像优先展示，其次按测速从高到低排列。
    results.sort_by(|a, b| {
        b.ok.cmp(&a.ok).then_with(|| {
            b.speed_kbps
                .partial_cmp(&a.speed_kbps)
                .unwrap_or(std::cmp::Ordering::Equal)
        })
    });
    Ok(results)
}

/// 从用户选择的镜像下载安装包，并使用 Tauri updater 的签名公钥校验。
#[tauri::command]
pub async fn update_download(app: AppHandle, mirror_id: String) -> Result<(), String> {
    let state = app.state::<AppState>();
    let _guard = state.update_lock.lock().await;
    let (update, version, notes) = {
        let guard = state
            .update
            .lock()
            .map_err(|_| "更新状态不可用".to_string())?;
        let update = guard
            .clone()
            .ok_or_else(|| "没有可用的更新".to_string())?;
        let version = update.version.clone();
        let notes = update.body.clone();
        (update, version, notes)
    };
    let mirror = MIRRORS
        .iter()
        .find(|mirror| mirror.id == mirror_id)
        .ok_or_else(|| "未知的下载镜像".to_string())?;
    let label = mirror.label;
    let url = mirror_url(update.download_url.as_str(), mirror);

    if let Ok(mut guard) = state.update_bytes.lock() {
        *guard = None;
    }

    let client = reqwest::Client::builder()
        .user_agent("AutoCredit")
        .connect_timeout(Duration::from_secs(20))
        .read_timeout(Duration::from_secs(60))
        .timeout(Duration::from_secs(1_800))
        .no_gzip()
        .build()
        .map_err(|error| update_failure(&app, &version, &notes, format!("下载失败：{error}")))?;
    let response = client
        .get(&url)
        .header(reqwest::header::ACCEPT_ENCODING, "identity")
        .send()
        .await
        .map_err(|error| update_failure(&app, &version, &notes, format!("下载失败：{error}")))?;
    if !response.status().is_success() {
        return Err(update_failure(
            &app,
            &version,
            &notes,
            format!("镜像返回 HTTP {}", response.status().as_u16()),
        ));
    }
    let total = response
        .headers()
        .get(reqwest::header::CONTENT_LENGTH)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.parse::<u64>().ok());

    let _ = app.emit(
        "update:status",
        UpdateStatus {
            phase: UpdatePhase::Downloading,
            message: format!("正在从 {label} 下载新版本 {version}… 0%"),
            version: Some(version.clone()),
            notes: notes.clone(),
            progress: Some(0.0),
        },
    );

    let mut stream = response.bytes_stream();
    let mut bytes = Vec::with_capacity(total.unwrap_or(4_500_000) as usize);
    let mut received = 0u64;
    let mut last_percent = -1i32;
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|error| {
            update_failure(&app, &version, &notes, format!("下载中断：{error}"))
        })?;
        received += chunk.len() as u64;
        bytes.extend_from_slice(&chunk);
        if let Some(total) = total {
            if total > 0 {
                let percent = (received as f64 / total as f64 * 100.0).min(100.0);
                let rounded = percent as i32;
                if rounded != last_percent {
                    last_percent = rounded;
                    let _ = app.emit(
                        "update:status",
                        UpdateStatus {
                            phase: UpdatePhase::Downloading,
                            message: format!(
                                "正在从 {label} 下载新版本 {version}… {rounded}%"
                            ),
                            version: Some(version.clone()),
                            notes: notes.clone(),
                            progress: Some(percent),
                        },
                    );
                }
            }
        }
    }
    if bytes.is_empty() {
        return Err(update_failure(
            &app,
            &version,
            &notes,
            "镜像没有返回安装包".to_string(),
        ));
    }
    update
        .verify(&bytes)
        .map_err(|error| update_failure(&app, &version, &notes, format!("镜像文件校验失败：{error}")))?;
    if let Ok(mut guard) = state.update_bytes.lock() {
        *guard = Some(bytes);
    }
    if let Ok(mut guard) = state.update_ready_version.lock() {
        *guard = Some(version.clone());
    }
    let _ = app.emit(
        "update:status",
        UpdateStatus {
            phase: UpdatePhase::Ready,
            message: format!("新版本 {version} 已从 {label} 下载并校验完成"),
            version: Some(version),
            notes,
            progress: Some(100.0),
        },
    );
    Ok(())
}

#[tauri::command]
pub async fn update_check(app: AppHandle, manual: Option<bool>) {
    let manual = manual != Some(false);
    let state = app.state::<AppState>();
    if !state.is_packaged {
        let _ = app.emit(
            "update:status",
            UpdateStatus {
                phase: UpdatePhase::Blocked,
                message: "开发模式下不检查更新".into(),
                version: None,
                notes: None,
                progress: None,
            },
        );
        return;
    }
    // 串行化更新检查，避免定时检查与手动检查同时下载。
    let _guard = state.update_lock.lock().await;

    if manual {
        let _ = app.emit(
            "update:status",
            UpdateStatus {
                phase: UpdatePhase::Checking,
                message: "正在检查更新…".into(),
                version: None,
                notes: None,
                progress: None,
            },
        );
    }

    let allow_prerelease = state
        .store
        .lock()
        .map(|store| store.settings().allow_prerelease)
        .unwrap_or(false);
    match check_for_update(&app, allow_prerelease).await {
        Ok(Some(update)) => {
            let version = update.version.clone();
            let notes = update.body.clone();

            // 该版本已下载完成时直接提示重启，避免定时检查重复下载。
            let ready_version = state
                .update_ready_version
                .lock()
                .ok()
                .and_then(|guard| guard.clone());
            let already_ready = ready_version.as_deref() == Some(version.as_str());
            if let Ok(mut guard) = state.update.lock() {
                *guard = Some(update);
            }
            if already_ready {
                state
                    .logger
                    .info(format!("新版本 {version} 已下载，等待安装"));
                let _ = app.emit(
                    "update:status",
                    UpdateStatus {
                        phase: UpdatePhase::Ready,
                        message: format!("新版本 {version} 已下载，重启应用后完成安装"),
                        version: Some(version),
                        notes,
                        progress: Some(100.0),
                    },
                );
                return;
            }
            if let Ok(mut guard) = state.update_bytes.lock() {
                *guard = None;
            }
            if let Ok(mut guard) = state.update_ready_version.lock() {
                *guard = None;
            }

            let _ = app.emit(
                "update:status",
                UpdateStatus {
                    phase: UpdatePhase::Available,
                    message: format!("发现新版本 {version}，请选择下载镜像"),
                    version: Some(version.clone()),
                    notes,
                    progress: Some(0.0),
                },
            );
            state
                .logger
                .info(format!("发现新版本 {version}，等待选择下载镜像"));
        }
        Ok(None) => {
            if manual {
                let version = app.package_info().version.to_string();
                let _ = app.emit(
                    "update:status",
                    UpdateStatus {
                        phase: UpdatePhase::Latest,
                        message: format!("当前已是最新版本（{version}）"),
                        version: Some(version),
                        notes: None,
                        progress: None,
                    },
                );
            }
        }
        Err(error) => {
            if manual {
                let _ = app.emit(
                    "update:status",
                    UpdateStatus {
                        phase: UpdatePhase::Error,
                        message: format!("检查更新失败：{error}"),
                        version: None,
                        notes: None,
                        progress: None,
                    },
                );
            } else {
                // 后台自动检查失败只记录日志，不打断用户。
                state.logger.warn(format!("后台检查更新失败：{error}"), None);
            }
        }
    }
}

#[tauri::command]
pub async fn update_install(app: AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let update = state
        .update
        .lock()
        .map_err(|_| "更新状态不可用".to_string())?
        .clone()
        .ok_or_else(|| "没有可安装的更新".to_string())?;
    let bytes = state
        .update_bytes
        .lock()
        .map_err(|_| "更新状态不可用".to_string())?
        .clone()
        .ok_or_else(|| "更新尚未下载完成".to_string())?;
    update
        .install(bytes)
        .map_err(|error| format!("安装失败：{error}"))?;
    if let Ok(mut guard) = state.update_bytes.lock() {
        *guard = None;
    }
    if let Ok(mut guard) = state.update_ready_version.lock() {
        *guard = None;
    }
    Ok(())
}

pub(crate) fn emit_state(app: &AppHandle) {
    let state = app.state::<AppState>();
    let _ = app.emit("state:update", state.bootstrap());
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

fn set_autostart(app: &AppHandle, enabled: bool) {
    use tauri_plugin_autostart::ManagerExt;
    let manager = app.autolaunch();
    let result = if enabled {
        manager.enable()
    } else {
        manager.disable()
    };
    if let Err(error) = result {
        app.state::<AppState>()
            .logger
            .warn(format!("更新开机自启动失败：{error}"), None);
    }
}

#[allow(dead_code)]
fn _unused(_: Option<GlobalSettings>, _: Option<AppConfig>, _: Option<&str>, _: Option<&str>) {
    let _ = now_iso();
    let _ = visible_app_ids;
}
