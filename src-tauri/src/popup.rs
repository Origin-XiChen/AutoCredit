use std::sync::Mutex;
use std::time::Duration;

use serde::Serialize;
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder,
};
use tokio::sync::oneshot;

use crate::models::{
    app_meta, AppId, PopupApp, PopupData, PopupResult, PopupTone, POPUP_SECONDS,
};

pub enum PopupOutcome {
    Cancelled(Vec<AppId>),
    Started(Vec<AppId>),
    Dismissed,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct PopupPhasePayload {
    phase: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    result: Option<PopupResult>,
}

struct Session {
    data: PopupData,
    cancel_tx: Option<oneshot::Sender<()>>,
}

#[derive(Default)]
pub struct PopupController {
    session: Mutex<Option<Session>>,
}

impl PopupController {
    pub fn data(&self) -> Option<PopupData> {
        self.session
            .lock()
            .ok()
            .and_then(|session| session.as_ref().map(|s| s.data.clone()))
    }

    pub fn cancel(&self) {
        if let Ok(mut guard) = self.session.lock() {
            if let Some(session) = guard.as_mut() {
                if let Some(tx) = session.cancel_tx.take() {
                    let _ = tx.send(());
                }
            }
        }
    }

    fn remove_pending(&self, id: Option<AppId>) -> Option<PopupData> {
        let mut guard = self.session.lock().ok()?;
        let session = guard.as_mut()?;
        session.cancel_tx.as_ref()?; // 倒计时结束后，已开始的任务仍需展示真实结果。
        let previous = session.data.apps.len();
        session.data.apps.retain(|item| id.is_some_and(|id| item.id != id));
        if session.data.apps.is_empty() {
            if let Some(tx) = session.cancel_tx.take() {
                let _ = tx.send(());
            }
            return None;
        }
        (session.data.apps.len() != previous).then(|| session.data.clone())
    }

    fn take(&self) -> Option<Session> {
        self.session.lock().ok().and_then(|mut session| session.take())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn countdown_keeps_other_apps_and_wakes_when_last_one_is_disabled() {
        let (tx, mut rx) = oneshot::channel();
        let apps = [AppId::Qoder, AppId::Trae]
            .into_iter()
            .map(|id| PopupApp { id, name: app_meta(id).name.into() })
            .collect();
        let controller = PopupController {
            session: Mutex::new(Some(Session {
                data: PopupData { apps, seconds: POPUP_SECONDS },
                cancel_tx: Some(tx),
            })),
        };
        let updated = controller.remove_pending(Some(AppId::Qoder)).unwrap();
        assert_eq!(updated.apps.len(), 1);
        assert_eq!(updated.apps[0].id, AppId::Trae);
        assert_eq!(rx.try_recv(), Err(oneshot::error::TryRecvError::Empty));
        controller.remove_pending(Some(AppId::Trae));
        assert!(controller.data().unwrap().apps.is_empty());
        assert_eq!(rx.try_recv(), Ok(()));
    }
}

fn popup_height(count: usize) -> f64 {
    124.0 + count as f64 * 16.0
}

/// 关闭平台或暂停自动签到时缩减倒计时名单，不视为用户取消当天签到。
pub fn remove_pending(app: &AppHandle, id: Option<AppId>) {
    let state = app.state::<crate::state::AppState>();
    if let Some(data) = state.popup.remove_pending(id) {
        if let Some(window) = app.get_webview_window("popup") {
            let _ = window.set_size(tauri::LogicalSize::new(372.0, popup_height(data.apps.len())));
            position(&window);
            let _ = app.emit_to("popup", "popup:update", data);
        }
    }
}

pub async fn show(app: AppHandle, controller: &PopupController, ids: Vec<AppId>) -> PopupOutcome {
    if ids.is_empty() {
        return PopupOutcome::Dismissed;
    }

    let apps = ids
        .iter()
        .map(|id| PopupApp {
            id: *id,
            name: app_meta(*id).name.to_string(),
        })
        .collect::<Vec<_>>();
    let (cancel_tx, cancel_rx) = oneshot::channel();
    if let Ok(mut guard) = controller.session.lock() {
        if guard.is_some() {
            return PopupOutcome::Dismissed;
        }
        *guard = Some(Session {
            data: PopupData { apps, seconds: POPUP_SECONDS },
            cancel_tx: Some(cancel_tx),
        });
    } else {
        return PopupOutcome::Dismissed;
    }

    let height = popup_height(ids.len());
    if let Some(existing) = app.get_webview_window("popup") {
        let _ = existing.close();
    }
    let builder = WebviewWindowBuilder::new(&app, "popup", WebviewUrl::App("popup.html".into()))
        .title("AutoCredit")
        .inner_size(372.0, height.min(320.0))
        .decorations(false)
        .transparent(true)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .closable(false)
        .shadow(false)
        .visible(false);

    let Ok(window) = builder.build() else {
        let _ = controller.take();
        return PopupOutcome::Dismissed;
    };
    position(&window);
    let _ = window.show();

    tokio::select! {
        _ = cancel_rx => (),
        _ = tokio::time::sleep(Duration::from_secs(POPUP_SECONDS)) => (),
    }
    let (cancelled, remaining) = {
        let Ok(mut guard) = controller.session.lock() else {
            return PopupOutcome::Dismissed;
        };
        let Some(session) = guard.as_mut() else {
            return PopupOutcome::Dismissed;
        };
        let ids = session.data.apps.iter().map(|item| item.id).collect::<Vec<_>>();
        (session.cancel_tx.take().is_none(), ids)
    };
    if cancelled {
        controller.take();
        dismiss(&app).await;
        return if remaining.is_empty() {
            PopupOutcome::Dismissed
        } else {
            PopupOutcome::Cancelled(remaining)
        };
    }
    let _ = app.emit_to(
        "popup",
        "popup:phase",
        PopupPhasePayload { phase: "running", result: None },
    );
    PopupOutcome::Started(remaining)
}

/// 先展示每个程序的结果，再淡出关闭。
pub async fn finish(app: &AppHandle, result: PopupResult) {
    let state = app.state::<crate::state::AppState>();
    if state.popup.take().is_none() {
        return;
    }
    if result.items.is_empty() {
        dismiss(app).await;
        return;
    }
    let phase = match result.tone {
        PopupTone::Success => "success",
        PopupTone::Notice => "notice",
        PopupTone::Error => "error",
    };
    let _ = app.emit_to(
        "popup",
        "popup:phase",
        PopupPhasePayload {
            phase,
            result: Some(result),
        },
    );
    tokio::time::sleep(Duration::from_millis(1100)).await;
    dismiss(app).await;
}

async fn dismiss(app: &AppHandle) {
    let _ = app.emit_to("popup", "popup:dismiss", ());
    tokio::time::sleep(Duration::from_millis(180)).await;
    if let Some(window) = app.get_webview_window("popup") {
        let _ = window.close();
    }
}

pub(crate) fn position(window: &tauri::WebviewWindow) {
    let scale = window.scale_factor().unwrap_or(1.0);
    let size = window.outer_size().unwrap_or(tauri::PhysicalSize::new(372, 140));
    let (right, bottom) = work_area(window).unwrap_or_else(|| {
        let monitor = window
            .current_monitor()
            .ok()
            .flatten()
            .or_else(|| window.primary_monitor().ok().flatten());
        match monitor {
            Some(monitor) => {
                let origin = monitor.position();
                let area = monitor.size();
                (
                    origin.x + area.width as i32,
                    origin.y + area.height as i32 - (80.0 * scale) as i32,
                )
            }
            None => (1920, 1080),
        }
    });
    let x = right - size.width as i32 - (18.0 * scale) as i32;
    let y = bottom - size.height as i32 - (24.0 * scale) as i32;
    let _ = window.set_position(PhysicalPosition::new(x, y));
}

#[cfg(windows)]
fn work_area(window: &tauri::WebviewWindow) -> Option<(i32, i32)> {
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MonitorFromWindow, MONITORINFO, MONITOR_DEFAULTTONEAREST,
    };
    use windows_sys::Win32::UI::WindowsAndMessaging::{
        SystemParametersInfoW, SPI_GETWORKAREA,
    };

    // 优先使用主窗口所在显示器的工作区，避免多显示器时弹窗跑到主屏。
    let hwnd = window
        .app_handle()
        .get_webview_window("main")
        .and_then(|main| main.hwnd().ok())
        .or_else(|| window.hwnd().ok());
    if let Some(hwnd) = hwnd {
        let monitor = unsafe { MonitorFromWindow(hwnd.0, MONITOR_DEFAULTTONEAREST) };
        if !monitor.is_null() {
            let mut info: MONITORINFO = unsafe { std::mem::zeroed() };
            info.cbSize = std::mem::size_of::<MONITORINFO>() as u32;
            if unsafe { GetMonitorInfoW(monitor, &mut info) } != 0 {
                let rect = info.rcWork;
                return Some((rect.right, rect.bottom));
            }
        }
    }

    let mut rect = RECT {
        left: 0,
        top: 0,
        right: 0,
        bottom: 0,
    };
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            &mut rect as *mut RECT as *mut _,
            0,
        )
    };
    if ok == 0 {
        return None;
    }
    Some((rect.right, rect.bottom))
}

#[cfg(not(windows))]
fn work_area(_window: &tauri::WebviewWindow) -> Option<(i32, i32)> {
    None
}
