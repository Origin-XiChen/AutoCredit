use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Emitter, Manager, WebviewUrl, WebviewWindowBuilder};
use tokio::sync::oneshot;

use crate::state::AppState;

#[derive(Default)]
pub struct PromptController {
    sender: Mutex<Option<oneshot::Sender<bool>>>,
}

impl PromptController {
    pub fn answer(&self, accept: bool) {
        if let Ok(mut guard) = self.sender.lock() {
            if let Some(tx) = guard.take() {
                let _ = tx.send(accept);
            }
        }
    }

    fn is_active(&self) -> bool {
        self.sender
            .lock()
            .map(|guard| guard.is_some())
            .unwrap_or(false)
    }

    fn clear(&self) {
        if let Ok(mut guard) = self.sender.lock() {
            let _ = guard.take();
        }
    }
}

/// 在右下角弹出豆包重启确认窗口；20 秒内未响应视为跳过，不会重启客户端。
pub async fn ask_doubao_restart(app: &AppHandle) -> bool {
    let state = app.state::<AppState>();
    if state.prompt.is_active() {
        return false;
    }
    if let Some(existing) = app.get_webview_window("doubao-prompt") {
        let _ = existing.close();
    }

    let (tx, rx) = oneshot::channel();
    match state.prompt.sender.lock() {
        Ok(mut guard) => *guard = Some(tx),
        Err(_) => return false,
    }

    let builder = WebviewWindowBuilder::new(
        app,
        "doubao-prompt",
        WebviewUrl::App("prompt.html".into()),
    )
    .title("AutoCredit")
    .inner_size(400.0, 190.0)
    .decorations(false)
    .transparent(true)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .closable(false)
    .shadow(false)
    .visible(false);

    let Ok(window) = builder.build() else {
        state.prompt.clear();
        return false;
    };
    crate::popup::position(&window);
    if let Some(popup) = app.get_webview_window("popup") {
        if let (Ok(popup_pos), Ok(size)) = (popup.outer_position(), window.outer_size()) {
            let _ = window.set_position(tauri::PhysicalPosition::new(
                popup_pos.x,
                (popup_pos.y - size.height as i32 - 10).max(0),
            ));
        }
    }
    let _ = window.show();
    let _ = window.set_focus();

    let accepted = tokio::select! {
        answer = rx => answer.unwrap_or(false),
        _ = tokio::time::sleep(Duration::from_secs(32)) => false,
    };
    state.prompt.clear();
    let _ = app.emit_to("doubao-prompt", "prompt:dismiss", ());
    tokio::time::sleep(Duration::from_millis(160)).await;
    if let Some(window) = app.get_webview_window("doubao-prompt") {
        let _ = window.close();
    }
    accepted
}
