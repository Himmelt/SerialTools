//! 日志与录制命令：原始日志库（SQLite）的录制、导出、打开与历史文件管理。
//!
//! 存储、区间录制、文本化导出全部在 `serialtools_core` 里实现，这里只做
//! Tauri 命令包装、系统文件对话框与用系统关联程序打开文件。

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serialtools_core::{
    export_raw_db, Dirs, ExportFormat, ExportOptions, HistoryFile, LogLine, Registry,
};
use tauri::{AppHandle, State};
use tauri_plugin_dialog::DialogExt;

use crate::state::{now_ms, sys_line};

fn lock_ok<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// 上次导出所选目录：下次导出的重名检查以此为基准（没有则用文档目录）。
static LAST_SAVE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

fn documents_dir() -> PathBuf {
    let base = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    Path::new(&base).join("Documents")
}

/// 默认文件名在目标目录已存在时自动追加序号（-2、-3…），
/// 避免时间戳相同的连续导出每次都弹「是否覆盖」。
fn bump_duplicate_name(dir: &Path, default_name: &str) -> String {
    if !dir.join(default_name).exists() {
        return default_name.to_string();
    }
    let stem = Path::new(default_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| default_name.to_string());
    let ext = Path::new(default_name)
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

fn shell_open_file(path: &str, fallback_notepad: bool) {
    #[cfg(windows)]
    crate::webview2::shell_open(path, fallback_notepad);
    #[cfg(not(windows))]
    {
        let _ = fallback_notepad;
        let _ = path;
    }
}

/// 前端传入的导出选项；与 GPUI 的导出对话框字段一致。
#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase", default)]
pub struct ExportUiOptions {
    /// `text` / `hex`
    pub format: String,
    pub encoding: String,
    pub with_ts: bool,
    pub with_kind: bool,
    pub include_sys: bool,
    /// 本地时区相对 UTC 的分钟偏移（东八区为 +480）
    pub tz_offset_minutes: i32,
}

impl Default for ExportUiOptions {
    fn default() -> Self {
        Self {
            format: "text".into(),
            encoding: "utf-8".into(),
            with_ts: true,
            with_kind: true,
            include_sys: true,
            tz_offset_minutes: 0,
        }
    }
}

impl ExportUiOptions {
    fn to_core(&self) -> ExportOptions {
        ExportOptions {
            format: if self.format == "hex" {
                ExportFormat::Hex
            } else {
                ExportFormat::Text
            },
            encoding: self.encoding.clone(),
            with_ts: self.with_ts,
            with_kind: self.with_kind,
            include_sys: self.include_sys,
            tz_offset_minutes: self.tz_offset_minutes,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ExportOutcome {
    pub records: u64,
    pub bytes: u64,
}

fn export_to_file(src: &str, dest: &str, opts: &ExportOptions) -> Result<ExportOutcome, String> {
    let file = std::fs::File::create(dest).map_err(|e| format!("创建 {dest} 失败: {e}"))?;
    let mut writer = std::io::BufWriter::new(file);
    let stats = export_raw_db(src, &mut writer, opts)?;
    writer.flush().map_err(|e| e.to_string())?;
    Ok(ExportOutcome {
        records: stats.records,
        bytes: stats.bytes,
    })
}

/// 把原始日志库按选项导出为临时文本，再交给系统关联程序打开。
fn open_as_text(src: &str, tag: &str, opts: &ExportOptions) -> Result<(), String> {
    let tmp = std::env::temp_dir().join(format!("serialtools-{tag}-{}.log", now_ms()));
    let dest = tmp.to_string_lossy().into_owned();
    export_to_file(src, &dest, opts)?;
    shell_open_file(&dest, true);
    Ok(())
}

#[tauri::command]
pub async fn export_session_log(
    state: State<'_, Arc<Registry>>,
    id: String,
    dest: String,
    opts: ExportUiOptions,
) -> Result<ExportOutcome, String> {
    let registry = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        registry.raw_flush(&id);
        let src = registry.log_path(&id).ok_or("还没有自动记录的日志文件")?;
        export_to_file(&src, &dest, &opts.to_core())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 导出历史页里的某个原始日志库（自动 / 录制均可）。
#[tauri::command]
pub async fn export_raw_file(
    path: String,
    dest: String,
    opts: ExportUiOptions,
) -> Result<ExportOutcome, String> {
    tauri::async_runtime::spawn_blocking(move || {
        if !Path::new(&path).exists() {
            return Err("文件已不存在，刷新试试".into());
        }
        export_to_file(&path, &dest, &opts.to_core())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 打开当前会话的自动日志：按选项文本化到临时文件后用系统关联程序打开。
#[tauri::command]
pub async fn log_reveal(
    state: State<'_, Arc<Registry>>,
    id: String,
    opts: ExportUiOptions,
) -> Result<(), String> {
    let registry = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        registry.raw_flush(&id);
        let src = registry.log_path(&id).ok_or("还没有自动记录的日志文件")?;
        open_as_text(&src, "preview", &opts.to_core())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 打开历史页里的某个原始日志库：导出临时文本后用系统关联程序打开。
#[tauri::command]
pub async fn history_open(path: String, opts: ExportUiOptions) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        if !Path::new(&path).exists() {
            return Err("文件已不存在，刷新试试".into());
        }
        open_as_text(&path, "history", &opts.to_core())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// 开始录制：`path` 为空时写到默认录制目录 `records/record-{stamp}-{id}.db`。
#[tauri::command]
pub fn log_record_start(
    state: State<'_, Arc<Registry>>,
    id: String,
    session_name: String,
    stamp: String,
    path: Option<String>,
) -> Result<String, String> {
    state.raw_record_start(&id, &session_name, &stamp, path.as_deref(), now_ms())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RecordStopOutcome {
    pub path: String,
    pub records: u64,
}

/// 停止录制并在后台物化录制库（按区间从自动日志库补帧），完成后返回路径与条数。
#[tauri::command]
pub async fn log_record_stop(
    state: State<'_, Arc<Registry>>,
    id: String,
) -> Result<Option<RecordStopOutcome>, String> {
    let registry = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let Some(mut rec) = registry.raw_record_stop(&id, now_ms())? else {
            return Ok(None);
        };
        let path = rec.path().to_string_lossy().into_owned();
        let records = rec.materialize()?;
        Ok(Some(RecordStopOutcome { path, records }))
    })
    .await
    .map_err(|e| e.to_string())?
}

#[tauri::command]
pub fn log_record_pause(state: State<'_, Arc<Registry>>, id: String) -> Result<(), String> {
    state.raw_record_pause(&id, now_ms()).map(|_| ())
}

#[tauri::command]
pub fn log_record_resume(state: State<'_, Arc<Registry>>, id: String) -> Result<(), String> {
    state.raw_record_resume(&id, now_ms()).map(|_| ())
}

/// 追加一条 SYS 行（同时写入原始日志库），返回由 core 统一编号的日志行。
#[tauri::command]
pub fn log_sys(state: State<'_, Arc<Registry>>, id: String, text: String) -> LogLine {
    sys_line(state.inner(), &id, text)
}

#[tauri::command]
pub fn log_path(state: State<'_, Arc<Registry>>, id: String) -> Option<String> {
    state.log_path(&id)
}

/// 弹出“另存为”对话框（系统自带覆盖确认）。用户取消时返回 None。
#[tauri::command]
pub async fn pick_save_path(
    app: AppHandle,
    default_name: String,
) -> Result<Option<String>, String> {
    let start_dir = lock_ok(&LAST_SAVE_DIR)
        .clone()
        .unwrap_or_else(documents_dir);
    let default_name = bump_duplicate_name(&start_dir, &default_name);
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter("日志数据库", &["db"])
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
                *lock_ok(&LAST_SAVE_DIR) = Some(parent.to_path_buf());
            }
            Ok(Some(path.to_string_lossy().into_owned()))
        }
        None => Ok(None),
    }
}

/// 设置页展示用：计算默认日志/录制目录的真实路径。
#[tauri::command]
pub fn default_dirs(state: State<'_, Arc<Registry>>) -> Dirs {
    state.default_dirs()
}

/// 用资源管理器打开目录；目录不存在时先创建。
#[tauri::command]
pub fn open_folder(path: String) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("目录为空".into());
    }
    let dir = PathBuf::from(path);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    shell_open_file(&dir.to_string_lossy(), true);
    Ok(())
}

/// 用系统默认浏览器打开 http/https 链接。
#[tauri::command]
pub fn open_url(url: String) -> Result<(), String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Err("仅支持打开 http/https 链接".into());
    }
    shell_open_file(&url, false);
    Ok(())
}

#[tauri::command]
pub fn history_list(state: State<'_, Arc<Registry>>) -> Result<Vec<HistoryFile>, String> {
    state.history_list()
}

#[tauri::command]
pub fn history_delete(state: State<'_, Arc<Registry>>, path: String) -> Result<(), String> {
    state.history_delete(&path)
}

#[tauri::command]
pub fn history_clear(state: State<'_, Arc<Registry>>) -> Result<usize, String> {
    state.history_clear()
}
