//! 配置读写与应用数据目录。
//!
//! 配置落盘用「写临时文件再 rename」的原子替换：直接 write 若中途崩溃/断电
//! 会留下半截 JSON，导致下次启动配置全部读不出。

use std::path::PathBuf;

use tauri::{AppHandle, Manager, State};
use tauri_plugin_dialog::DialogExt;

use crate::state::{AppConfig, AppState, LockExt};

/// 应用数据根目录：Windows 下固定用 %APPDATA%\SerialTools，
/// 避免 Tauri 按 bundle identifier 生成 org.soraworld.serialtools 目录。
pub(crate) fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        if let Ok(base) = std::env::var("APPDATA") {
            return Ok(PathBuf::from(base).join("SerialTools"));
        }
    }
    app.path().app_config_dir().map_err(|e| e.to_string())
}

/// 启动时装载配置：建数据目录、迁移旧版本配置、读入 `AppState`。
pub(crate) fn load(app: &AppHandle) -> Result<(), Box<dyn std::error::Error>> {
    let dir = app_data_dir(app)?;
    std::fs::create_dir_all(&dir)?;
    let path = dir.join("serialtools.json");

    /* 旧版本配置在 %APPDATA%\com.serialtools.app，首次启动时迁移一次 */
    if !path.exists() {
        #[cfg(windows)]
        if let Ok(base) = std::env::var("APPDATA") {
            let old = PathBuf::from(base)
                .join("com.serialtools.app")
                .join("serialtools.json");
            if old.exists() {
                let _ = std::fs::copy(&old, &path);
            }
        }
    }

    let cfg = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<AppConfig>(&s).ok())
        .unwrap_or_default();
    let state = app.state::<AppState>();
    *state.config.lock_ok() = cfg;
    *state.config_path.lock_ok() = Some(path);
    Ok(())
}

#[tauri::command]
pub fn get_config(state: State<AppState>) -> AppConfig {
    state.config.lock_ok().clone()
}

#[tauri::command]
pub fn save_config(state: State<AppState>, config: AppConfig) -> Result<(), String> {
    let path = state.config_path.lock_ok().clone();
    let path = path.ok_or("配置路径未初始化")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    *state.config.lock_ok() = config;
    Ok(())
}

/// 选择目录（用于日志/录制路径设置），取消返回 None。
#[tauri::command]
pub async fn pick_dir(app: AppHandle) -> Result<Option<String>, String> {
    let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().blocking_pick_folder())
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
