#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! SerialTools 入口：只负责装配与命令注册。
//!
//! 串口 / 网络 / 断帧 / 行组装 / 原始日志（SQLite）/ 配置 / 编码全部来自
//! 共享的 `serialtools-core`；本 crate 只是 Tauri 外壳：薄命令包装、
//! 窗口控制、对话框与事件桥。

mod config;
mod conn;
mod event;
mod lifecycle;
mod log;
mod state;
mod update;
#[cfg(windows)]
mod webview2;
mod window;

use std::sync::Arc;

use serialtools_core::Registry;
use tauri::Manager;

fn main() {
    #[cfg(windows)]
    if !webview2::ensure_runtime() {
        std::process::exit(1);
    }

    let registry = Arc::new(Registry::new());
    /* 启动时装载一次配置：填充 cache（日志/录制目录、编码等依赖它） */
    let initial_config = registry.load_config();
    let update_prefs = serialtools_core::update::prefs_from_settings(&initial_config.settings);
    let update_manager = Arc::new(update::UpdateManager::new(update_prefs));

    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .on_window_event(window::on_window_event)
        .manage(registry)
        .manage(update_manager)
        .setup(|app| {
            if let Some(w) = app.get_webview_window("main") {
                window::fit_and_center(&w);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            conn::list_ports,
            conn::list_local_ips,
            conn::open_serial,
            conn::open_net,
            conn::close_conn,
            conn::drop_session,
            conn::get_status,
            conn::set_recv_options,
            conn::clear_session,
            conn::send_item,
            config::get_config,
            config::save_config,
            config::pick_dir,
            log::export_session_log,
            log::export_raw_file,
            log::log_reveal,
            log::history_open,
            log::history_list,
            log::history_delete,
            log::history_clear,
            log::log_record_start,
            log::log_record_stop,
            log::log_record_pause,
            log::log_record_resume,
            log::log_sys,
            log::log_path,
            log::pick_save_path,
            log::default_dirs,
            log::open_folder,
            log::open_url,
            window::win_minimize,
            window::win_toggle_maximize,
            window::win_close,
            lifecycle::active_work,
            lifecycle::graceful_exit,
            update::update_init,
            update::update_snapshot,
            update::update_open,
            update::update_close,
            update::update_check,
            update::update_set_source,
            update::update_toggle_auto_check,
            update::update_start_download,
            update::update_cancel_download,
            update::update_ignore,
            update::update_restore,
            update::apply_update
        ])
        .run(tauri::generate_context!());

    if let Err(error) = result {
        #[cfg(windows)]
        webview2::report_startup_failure(&error.to_string());
        #[cfg(not(windows))]
        eprintln!("启动 Tauri 应用失败：{error}");
        std::process::exit(1);
    }
}
