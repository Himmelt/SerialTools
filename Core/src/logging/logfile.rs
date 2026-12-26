//! 日志落盘与录制、导出、历史文件。
//!
//! 外层锁只用于查 / 建条目，写盘各自持有内层锁，避免一个会话的慢盘拖住其他会话
//! （与 Tauri2 `state.rs` 的 `log_of` / `SessionLog` 分层一致）。
//! 这里只放纯文件操作；会话句柄表在 [`crate::registry::Registry`] 里。

use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};

/// 每会话的落盘句柄：`auto` 为随连接自动记录的文件（重开连接时重建），
/// `record` 为「录制」产生的独立文件。
#[derive(Default)]
pub(crate) struct SessionLog {
    pub(crate) auto: Option<File>,
    pub(crate) auto_path: Option<PathBuf>,
    pub(crate) record: Option<File>,
    pub(crate) record_path: Option<PathBuf>,
}

/// 时间戳里的非法文件名字符统一换成 `-`（与前端 `stamp.replace(/[\\/:*?"<>| ]/g,'-')` 一致）。
pub(crate) fn safe_stamp(stamp: &str) -> String {
    stamp
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' | ' ' => '-',
            other => other,
        })
        .collect()
}

/// 追加模式打开（不存在则创建）。
pub(crate) fn open_append(path: &Path) -> Result<File, String> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .map_err(|e| e.to_string())
}

/// 把文本追加到 auto 与录制文件。
pub(crate) fn append_text(entry: &mut SessionLog, text: &str) -> Result<(), String> {
    if let Some(f) = entry.auto.as_mut() {
        f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    if let Some(f) = entry.record.as_mut() {
        f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 校验目标文件确实位于历史日志 / 录制目录内，拒绝目录穿越与任意路径删除。
pub(crate) fn ensure_history_file(path: &str, dirs: &[PathBuf]) -> Result<PathBuf, String> {
    let target = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    if !target.is_file() {
        return Err("目标不是文件".into());
    }
    for dir in dirs {
        let Ok(dir) = std::fs::canonicalize(dir) else {
            continue;
        };
        if target.starts_with(&dir) {
            return Ok(target);
        }
    }
    Err("路径不在历史日志目录内".into())
}
