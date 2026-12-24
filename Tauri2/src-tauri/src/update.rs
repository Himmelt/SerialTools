//! 在线更新命令：检查 GitHub Release、下载新版本并重启替换。
//!
//! 更新协议与下载逻辑都在 `serialtools_core::update`，这里只做事件桥与进程退出。

use std::path::Path;

use serde::Serialize;
use serialtools_core::update::{self, ShellVariant, UpdateInfo, UpdateSource};
use tauri::{AppHandle, Emitter};

#[derive(Clone, Serialize)]
struct UpdateProgress {
    downloaded: u64,
    total: u64,
}

#[tauri::command]
pub async fn check_update(source: UpdateSource) -> Result<UpdateInfo, String> {
    tauri::async_runtime::spawn_blocking(move || {
        update::check_update(ShellVariant::Tauri, source)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn download_update(app: AppHandle, info: UpdateInfo) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let mut progress = |downloaded: u64, total: u64| {
            let _ = app.emit("update-progress", UpdateProgress { downloaded, total });
        };
        update::download_update(&info, ShellVariant::Tauri, &mut progress)
            .map(|path| path.to_string_lossy().into_owned())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn apply_update(app: AppHandle, path: String) -> Result<(), String> {
    update::apply_update_and_restart(Path::new(&path))?;
    app.exit(0);
    Ok(())
}
