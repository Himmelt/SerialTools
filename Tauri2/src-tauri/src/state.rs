//! 外壳共用的小工具：时间戳与本地行（TX / SYS）构造。

use std::time::{SystemTime, UNIX_EPOCH};

use serialtools_core::{next_line_id, LineDir, LogLine, RawRecord, Registry};

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 按给定时间戳构造一条日志行。
pub(crate) fn sys_line_at(ts: u64, text: String) -> LogLine {
    LogLine {
        id: next_line_id(),
        dir: LineDir::Sys,
        ts,
        text,
        hex_text: String::new(),
        eol: None,
    }
}

/// 追加一条 SYS 行：同时写入原始日志库并返回给前端显示。
pub(crate) fn sys_line(registry: &Registry, sid: &str, text: String) -> LogLine {
    let ts = now_ms();
    let raw = RawRecord::sys(ts, &text);
    if let Err(e) = registry.log_local_raw(sid, &[raw]) {
        eprintln!("[serialtools] 追加原始日志失败：{e}");
    }
    sys_line_at(ts, text)
}
