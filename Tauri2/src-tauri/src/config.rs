//! 配置读写命令：格式、路径与迁移都由 `serialtools_core` 统一处理。

use std::sync::Arc;

use serialtools_core::{AppConfig, Registry};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

#[tauri::command]
pub fn get_config(state: State<'_, Arc<Registry>>) -> AppConfig {
    state.load_config()
}

#[tauri::command]
pub fn save_config(state: State<'_, Arc<Registry>>, config: AppConfig) -> Result<(), String> {
    state.save_config(&config)
}

/// 选择目录（用于日志/录制路径设置），取消返回 None。
#[tauri::command]
pub async fn pick_dir(app: AppHandle) -> Result<Option<String>, String> {
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog().file().blocking_pick_folder()
    })
    .await
    .map_err(|e| e.to_string())?;
    match picked {
        Some(p) => {
            let path = p.into_path().map_err(|e| e.to_string())?;
            Ok(Some(path.to_string_lossy().into_owned()))
        }
        None => Ok(None),
    }
}
