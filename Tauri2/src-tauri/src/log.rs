//! 日志落盘：自动记录、录制、导出与历史文件管理。
//!
//! 每条连接自动建一个 `auto-*.log` 持续写入；「录制」另开独立文件。
//! 界面只显示最近若干行，导出则直接复制文件，不受界面行数限制。

use std::path::PathBuf;
use std::sync::Mutex;

use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::config::app_data_dir;
use crate::state::{existing_log, log_of, AppState, LockExt};

#[tauri::command]
pub fn save_log(path: String, content: String) -> Result<(), String> {
    std::fs::write(&path, content).map_err(|e| format!("写入 {} 失败: {}", path, e))
}

/// 上次导出所选目录：下次导出的重名检查以此为基准（没有则用文档目录）。
static LAST_SAVE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

fn documents_dir() -> PathBuf {
    let base = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&base).join("Documents")
}

/// 默认文件名在目标目录已存在时自动追加序号（-2、-3…），
/// 避免时间戳相同的连续导出每次都弹「是否覆盖」。
fn bump_duplicate_name(dir: &PathBuf, default_name: &str) -> String {
    if !dir.join(default_name).exists() {
        return default_name.to_string();
    }
    let stem = std::path::Path::new(default_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| default_name.to_string());
    let ext = std::path::Path::new(default_name)
        .extension()
        .map(|s| s.to_string_lossy().into_owned());
    for n in 2..50 {
        let candidate = match &ext {
            Some(e) => format!("{stem}-{n}.{e}"),
            None => format!("{stem}-{n}"),
        };
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    default_name.to_string()
}

/// 读取设置里的目录；留空时用 fallback（应用数据目录 logs）。
fn configured_dir(state: &AppState, key: &str, fallback: PathBuf) -> PathBuf {
    let value = state
        .config
        .lock_ok()
        .settings
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if value.is_empty() { fallback } else { PathBuf::from(value) }
}

/// 每会话自动记录日志的目录，可由设置里的 logDir 覆盖。
/// 每次连接新建 auto-{日期时间}-{id}.log，不再截断历史。
pub(crate) fn logs_dir(app: &AppHandle, state: &AppState) -> Result<PathBuf, String> {
    let fallback = app_data_dir(app)?.join("logs");
    let dir = configured_dir(state, "logDir", fallback);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// 录制文件目录，可由设置里的 recordDir 覆盖；默认与 logs 平级的 records。
pub(crate) fn record_dir(app: &AppHandle, state: &AppState) -> Result<PathBuf, String> {
    let fallback = app_data_dir(app)?.join("records");
    let dir = configured_dir(state, "recordDir", fallback);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// 打开串口/网络时调用：按日期时间新建该会话的自动记录文件。返回文件路径。
#[tauri::command]
pub fn log_reset(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    stamp: String,
) -> Result<String, String> {
    let dir = logs_dir(&app, &state)?;
    let safe_stamp = stamp.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|', ' '], "-");
    let path = dir.join(format!("auto-{safe_stamp}-{id}.log"));
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let log = log_of(state.inner(), &id);
    let mut entry = log.lock_ok();
    entry.auto = Some(file);
    entry.auto_path = Some(path.clone());
    Ok(path.to_string_lossy().into_owned())
}

/// 追加一段日志文本（已含时间戳前缀与换行）到 auto 与录制文件。
#[tauri::command]
pub fn log_append(state: State<AppState>, id: String, text: String) -> Result<(), String> {
    let log = log_of(state.inner(), &id);
    let mut entry = log.lock_ok();
    use std::io::Write;
    if let Some(f) = entry.auto.as_mut() {
        f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    if let Some(f) = entry.record.as_mut() {
        f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 开始录制：新建一个独立文件，后续追加的内容同时写进去。返回文件路径。
#[tauri::command]
pub fn log_record_start(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    stamp: String,
    path: Option<String>,
) -> Result<String, String> {
    let path = match path.filter(|p| !p.trim().is_empty()) {
        Some(p) => {
            let path = PathBuf::from(p);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            path
        }
        None => {
            let dir = record_dir(&app, &state)?;
            let safe_stamp = stamp.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|', ' '], "-");
            dir.join(format!("record-{safe_stamp}-{id}.log"))
        }
    };
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let log = log_of(state.inner(), &id);
    let mut entry = log.lock_ok();
    entry.record = Some(file);
    entry.record_path = Some(path.clone());
    Ok(path.to_string_lossy().into_owned())
}

/// 停止录制：关闭文件，返回录制文件路径。
#[tauri::command]
pub fn log_record_stop(state: State<AppState>, id: String) -> Result<Option<String>, String> {
    let log = log_of(state.inner(), &id);
    let mut entry = log.lock_ok();
    let _ = entry.record.take();
    Ok(entry
        .record_path
        .take()
        .map(|p| p.to_string_lossy().into_owned()))
}

/// 导出 = 把该会话的自动记录文件复制到目标路径（连接期间持续写入，复制的是当前完整内容）。
#[tauri::command]
pub fn log_export_copy(state: State<AppState>, id: String, dest: String) -> Result<u64, String> {
    let src = existing_log(state.inner(), &id)
        .and_then(|log| log.lock_ok().auto_path.clone())
        .ok_or("该会话还没有打开过连接，暂无记录可导出")?;
    std::fs::copy(&src, &dest).map_err(|e| format!("复制失败：{e}"))
}

/// 用系统文件关联打开会话的自动记录日志（相当于资源管理器里双击它）。
#[tauri::command]
pub fn log_reveal(state: State<AppState>, id: String) -> Result<(), String> {
    let path = existing_log(state.inner(), &id)
        .and_then(|log| log.lock_ok().auto_path.clone())
        .ok_or("该会话还没有打开过连接，暂无记录")?;
    if !path.exists() {
        return Err("记录文件不存在".into());
    }
    #[cfg(windows)]
    crate::webview2::shell_open(&path.to_string_lossy(), true);
    #[cfg(not(windows))]
    let _ = path;
    Ok(())
}

/// 弹出“另存为”对话框（系统自带覆盖确认）。用户取消时返回 None。
#[tauri::command]
pub async fn pick_save_path(app: AppHandle, default_name: String) -> Result<Option<String>, String> {
    let start_dir = LAST_SAVE_DIR.lock_ok().clone().unwrap_or_else(documents_dir);
    let default_name = bump_duplicate_name(&start_dir, &default_name);
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter("日志文件", &["log"])
            .add_filter("文本文件", &["txt"])
            .add_filter("所有文件", &["*"])
            .set_file_name(default_name)
            .blocking_save_file()
    })
    .await
    .map_err(|e| e.to_string())?;

    match picked {
        Some(p) => {
            let path = p.into_path().map_err(|e| e.to_string())?;
            if let Some(parent) = path.parent() {
                *LAST_SAVE_DIR.lock_ok() = Some(parent.to_path_buf());
            }
            Ok(Some(path.to_string_lossy().into_owned()))
        }
        None => Ok(None),
    }
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct DefaultDirs {
    log_dir: String,
    record_dir: String,
}

/// 设置页展示用：计算默认日志/录制目录的真实路径。
#[tauri::command]
pub fn default_dirs(app: AppHandle) -> Result<DefaultDirs, String> {
    let base = app_data_dir(&app)?;
    Ok(DefaultDirs {
        log_dir: base.join("logs").to_string_lossy().into_owned(),
        record_dir: base.join("records").to_string_lossy().into_owned(),
    })
}

/// 用资源管理器打开目录；目录不存在时先创建。
#[tauri::command]
pub fn open_folder(path: String) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("目录为空".into());
    }
    let dir = PathBuf::from(path);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    crate::webview2::shell_open(&dir.to_string_lossy(), true);
    #[cfg(not(windows))]
    let _ = &dir;
    Ok(())
}

/// 用系统默认浏览器打开 http/https 链接。
#[tauri::command]
pub fn open_url(url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("仅支持打开 http/https 链接".into());
    }
    #[cfg(windows)]
    crate::webview2::shell_open(&url, false);
    #[cfg(not(windows))]
    let _ = &url;
    Ok(())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HistoryFile {
    name: String,
    path: String,
    size: u64,
    modified: u64,
    kind: String,
}

fn list_history_dir(dir: &PathBuf, kind: &str) -> Vec<HistoryFile> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return out };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if ext != "log" && ext != "txt" {
            continue;
        }
        let meta = entry.metadata().ok();
        out.push(HistoryFile {
            name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            path: path.to_string_lossy().into_owned(),
            size: meta.as_ref().map(|m| m.len()).unwrap_or(0),
            modified: meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
            kind: kind.to_string(),
        });
    }
    out
}

/// 列出历史日志与录制文件，按修改时间倒序。
#[tauri::command]
pub fn history_list(app: AppHandle, state: State<AppState>) -> Result<Vec<HistoryFile>, String> {
    let logs = logs_dir(&app, &state)?;
    let records = record_dir(&app, &state)?;
    let mut items = list_history_dir(&logs, "log");
    items.extend(list_history_dir(&records, "record"));
    items.sort_by(|a, b| b.modified.cmp(&a.modified));
    Ok(items)
}

/// 校验目标文件确实位于历史日志/录制目录内，避免任意路径删除。
fn ensure_history_file(app: &AppHandle, state: &AppState, path: &str) -> Result<PathBuf, String> {
    let target = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    if !target.is_file() {
        return Err("目标不是文件".into());
    }
    let logs = std::fs::canonicalize(logs_dir(app, state)?).map_err(|e| e.to_string())?;
    let records = std::fs::canonicalize(record_dir(app, state)?).map_err(|e| e.to_string())?;
    if target.starts_with(&logs) || target.starts_with(&records) {
        Ok(target)
    } else {
        Err("路径不在历史日志目录内".into())
    }
}

#[tauri::command]
pub fn history_delete(app: AppHandle, state: State<AppState>, path: String) -> Result<(), String> {
    let target = ensure_history_file(&app, &state, &path)?;
    std::fs::remove_file(target).map_err(|e| e.to_string())
}

#[tauri::command]
pub fn history_open(app: AppHandle, state: State<AppState>, path: String) -> Result<(), String> {
    let target = ensure_history_file(&app, &state, &path)?;
    #[cfg(windows)]
    crate::webview2::shell_open(&target.to_string_lossy(), true);
    #[cfg(not(windows))]
    let _ = &target;
    Ok(())
}

/// 清空历史日志与录制文件；正在写入的文件会跳过。
#[tauri::command]
pub fn history_clear(app: AppHandle, state: State<AppState>) -> Result<usize, String> {
    let dirs = [logs_dir(&app, &state)?, record_dir(&app, &state)?];
    let mut removed = 0usize;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && std::fs::remove_file(path).is_ok() {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

#[tauri::command]
pub fn default_log_path() -> String {
    let base = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&base)
        .join("Documents")
        .join("serial-log.txt")
        .to_string_lossy()
        .into_owned()
}
