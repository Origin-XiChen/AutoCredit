use std::collections::HashSet;
use std::sync::Mutex;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

use crate::models::{app_meta, visible_app_ids, AppId, RunStatus};
use crate::state::AppState;

/// 需要用户手动处理的程序（登录态失效、配置缺失等）。
#[derive(Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AttentionApp {
    pub id: AppId,
    pub name: String,
    pub status: RunStatus,
    pub message: String,
}

#[derive(Serialize, Clone, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct AttentionData {
    pub apps: Vec<AttentionApp>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct FocusPayload {
    app_id: AppId,
}

#[derive(Default)]
pub struct AttentionController {
    /// 已经提醒过的程序；状态恢复前不重复弹窗。
    shown: Mutex<HashSet<AppId>>,
    /// 当前窗口展示的数据，用于避免重复刷新。
    last: Mutex<Option<AttentionData>>,
}

impl AttentionController {
    pub fn data(&self) -> Option<AttentionData> {
        self.last.lock().ok().and_then(|guard| guard.clone())
    }

    fn reconcile(&self, apps: &[AttentionApp]) -> (bool, bool) {
        let active = apps.iter().map(|app| app.id).collect::<HashSet<_>>();
        let Ok(mut shown) = self.shown.lock() else {
            return (false, false);
        };
        let newly = active.iter().any(|id| !shown.contains(id));
        let removed = shown.iter().any(|id| !active.contains(id));
        shown.retain(|id| active.contains(id));
        shown.extend(active);
        (newly, removed)
    }

    fn remember(&self, data: Option<AttentionData>) -> bool {
        let Ok(mut guard) = self.last.lock() else {
            return false;
        };
        if *guard == data {
            return false;
        }
        *guard = data;
        true
    }
}

/// 汇总当前所有已启用且需要手动处理的程序，在必要时弹出/刷新提醒窗口。
/// 这个提醒不受「签到提醒窗口」开关与全屏静默策略影响。
pub fn sync(app: &AppHandle) {
    let state = app.state::<AppState>();
    let config = state.config_snapshot();
    let mut apps = Vec::new();

    for id in visible_app_ids(&config.settings) {
        if !config
            .apps
            .get(&id)
            .map(|app| app.enabled)
            .unwrap_or(false)
        {
            continue;
        }
        let Some(runtime) = config.runtime.get(&id) else {
            continue;
        };
        if !matches!(
            runtime.status,
            RunStatus::NeedsAuth | RunStatus::NeedsSetup
        ) {
            continue;
        }
        apps.push(AttentionApp {
            id,
            name: app_meta(id).name.to_string(),
            status: runtime.status,
            message: if runtime.message.is_empty() {
                match runtime.status {
                    RunStatus::NeedsAuth => "登录态已失效，请重新登录客户端".into(),
                    _ => "配置不完整，请进入设置调整".into(),
                }
            } else {
                runtime.message.clone()
            },
        });
    }

    let data = AttentionData { apps };
    let (newly, removed) = state.attention.reconcile(&data.apps);
    let changed = state
        .attention
        .remember(if data.apps.is_empty() {
            None
        } else {
            Some(data.clone())
        });

    if data.apps.is_empty() {
        if removed || changed {
            close_window(app);
        }
        return;
    }

    if let Some(window) = app.get_webview_window("attention") {
        if changed || removed {
            let _ = window.emit("attention:update", &data);
        }
        return;
    }

    if newly {
        present(app, &data);
    }
}

pub fn dismiss(app: &AppHandle) {
    close_window(app);
}

/// 打开主界面并定位到对应程序的设置行。
pub fn open_app(app: &AppHandle, id: AppId) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
    let _ = app.emit("ui:attention", FocusPayload { app_id: id });
    close_window(app);
}

fn present(app: &AppHandle, data: &AttentionData) {
    let height = (132.0 + data.apps.len() as f64 * 56.0).min(420.0);
    let builder = WebviewWindowBuilder::new(
        app,
        "attention",
        WebviewUrl::App("attention.html".into()),
    )
    .title("AutoCredit")
    .inner_size(380.0, height)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .closable(false)
    .shadow(false)
    .visible(false);

    let Ok(window) = builder.build() else {
        return;
    };
    crate::popup::position(&window);
    // 如果签到倒计时窗口也在，叠在它上方，避免完全遮挡。
    if let Some(popup) = app.get_webview_window("popup") {
        if let (Ok(popup_pos), Ok(size)) = (popup.outer_position(), window.outer_size()) {
            let _ = window.set_position(PhysicalPosition::new(
                popup_pos.x,
                (popup_pos.y - size.height as i32 - 10).max(0),
            ));
        }
    }
    let _ = window.show();
}

fn close_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("attention") {
        let _ = window.close();
    }
}
