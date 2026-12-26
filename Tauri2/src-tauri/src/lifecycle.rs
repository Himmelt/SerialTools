//! 生命周期命令：退出前活动工作查询与统一安全退出。
//!
//! 所有收口逻辑都在 `serialtools_core`（`Registry::active_work` /
//! `Registry::prepare_exit`）；这里只做 IPC 桥接与进程退出。

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use serialtools_core::{ActiveWork, AppConfig, Registry};
use tauri::{AppHandle, State};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 当前活动工作（活动连接 + 未停止的录制）；关闭确认、更新确认共用。
#[tauri::command]
pub fn active_work(registry: State<'_, Arc<Registry>>) -> ActiveWork {
    registry.active_work()
}

/// 普通关闭窗口的安全退出：
/// 传入最新配置快照（或 `null` 使用 Core 权威缓存）→ Core 统一保存配置、
/// 刷写原始日志、结束录制区间 → 退出进程。
#[tauri::command]
pub fn graceful_exit(
    app: AppHandle,
    registry: State<'_, Arc<Registry>>,
    config: Option<AppConfig>,
) {
    let report = registry.prepare_exit(config.as_ref(), now_ms());
    if !report.ok() {
        eprintln!("[serialtools] 退出收口存在错误：{:?}", report.errors);
    }
    app.exit(0);
}
