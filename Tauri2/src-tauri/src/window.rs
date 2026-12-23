//! 窗口：无边框自绘标题栏需要的命令，以及启动时的尺寸收敛。

use std::sync::Arc;

use serialtools_core::Registry;
use tauri::{AppHandle, Emitter, Manager};

/// CloseRequested 拦截：还有接口在连接/监听时阻止关闭，交给前端弹确认框。
/// 标题栏 ✕、Alt+F4、任务栏关闭都会走到这里。
pub(crate) fn on_window_event(window: &tauri::Window, event: &tauri::WindowEvent) {
    if let tauri::WindowEvent::CloseRequested { api, .. } = event {
        let open = window
            .app_handle()
            .state::<Arc<Registry>>()
            .open_count();
        if open > 0 {
            api.prevent_close();
            let _ = window.emit("close-confirm", open);
        }
    }
}

fn main_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    app.get_webview_window("main")
}

/// 窗口比屏幕还大时先收缩，再居中。
/// 配置里的 `center: true` 只保证位置居中，尺寸超出屏幕时上下会被裁掉。
pub(crate) fn fit_and_center(w: &tauri::WebviewWindow) {
    let monitor = w
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| w.primary_monitor().ok().flatten());
    let Some(mon) = monitor else { return };
    let screen = mon.size();
    let scale = mon.scale_factor();
    let Ok(mut size) = w.outer_size() else { return };

    /* 留出任务栏和一圈边距，但不低于窗口最小尺寸 */
    let max_w = screen.width.saturating_sub((80.0 * scale) as u32).max(900);
    let max_h = screen.height.saturating_sub((120.0 * scale) as u32).max(600);
    if size.width > max_w || size.height > max_h {
        size = tauri::PhysicalSize::new(size.width.min(max_w), size.height.min(max_h));
        let _ = w.set_size(size);
    }

    let origin = mon.position();
    let x = origin.x + (screen.width.saturating_sub(size.width) / 2) as i32;
    let y = origin.y + (screen.height.saturating_sub(size.height) / 2) as i32;
    let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
}

#[tauri::command]
pub fn force_exit(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
pub fn win_minimize(app: AppHandle) {
    if let Some(w) = main_window(&app) {
        let _ = w.minimize();
    }
}

#[tauri::command]
pub fn win_toggle_maximize(app: AppHandle) -> bool {
    let Some(w) = main_window(&app) else {
        return false;
    };
    let maximized = w.is_maximized().unwrap_or(false);
    let _ = if maximized { w.unmaximize() } else { w.maximize() };
    !maximized
}

#[tauri::command]
pub fn win_close(app: AppHandle) {
    if let Some(w) = main_window(&app) {
        let _ = w.close();
    }
}
