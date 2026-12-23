#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

//! SerialTools 入口：只负责装配与命令注册，具体逻辑在下列模块里。
//!
//! 依赖方向单向：main → 领域（serial / net / log / window …）→ 内核（state / event / io）。
//! 领域之间互不引用，共用能力下沉到内核。

mod codec;
mod config;
mod event;
mod io;
mod local_ip;
mod log;
mod net;
mod serial;
mod state;
#[cfg(windows)]
mod webview2;
mod win_ports;
mod window;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::sync::Mutex;

use tauri::Manager;

use state::AppState;

fn main() {
    #[cfg(windows)]
    if !webview2::ensure_runtime() {
        std::process::exit(1);
    }

    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .on_window_event(window::on_window_event)
        .manage(AppState {
            sessions: Mutex::new(HashMap::new()),
            config: Mutex::new(state::AppConfig::default()),
            config_path: Mutex::new(None),
            logs: Mutex::new(HashMap::new()),
        })
        .setup(|app| {
            config::load(app.handle())?;
            if let Some(w) = app.get_webview_window("main") {
                window::fit_and_center(&w);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            serial::list_ports,
            serial::open_serial,
            net::open_net,
            local_ip::list_local_ips,
            state::close_conn,
            state::drop_session,
            state::get_status,
            io::send_data,
            config::get_config,
            config::save_config,
            config::pick_dir,
            log::save_log,
            log::pick_save_path,
            log::default_dirs,
            log::open_folder,
            log::open_url,
            log::history_list,
            log::history_delete,
            log::history_open,
            log::history_clear,
            codec::encode_text,
            log::default_log_path,
            log::log_reset,
            log::log_append,
            log::log_record_start,
            log::log_record_stop,
            log::log_export_copy,
            log::log_reveal,
            window::win_minimize,
            window::win_toggle_maximize,
            window::win_close,
            window::force_exit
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
