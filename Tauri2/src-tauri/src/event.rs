//! 事件出口：把 core 的 `CoreEvent` 转成 Tauri 事件发给前端。
//!
//! 断帧、解码、行组装都由 core 完成，这里只负责：
//! - 把 RX 原始记录追加到该会话的自动原始日志库；
//! - 把状态变化与已组装好的 `LogLine` 批次发给界面。

use std::sync::Arc;

use serde::Serialize;
use serialtools_core::{ConnInfo, CoreEvent, LogLine, Notifier, RawRecord, Registry};
use tauri::{AppHandle, Emitter};

use crate::state::{now_ms, sys_line_at};

/// 一批日志行（含本地生成的 SYS 行）；`bytes` 只统计真正的接收字节。
#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct RxPayload {
    id: String,
    lines: Vec<LogLine>,
    bytes: usize,
}

#[derive(Clone, Serialize)]
struct ConnPayload {
    id: String,
    #[serde(flatten)]
    info: ConnInfo,
}

#[derive(Clone, Serialize)]
struct ClosedPayload {
    id: String,
    reason: String,
}

/// 在后台线程里追加一条 SYS 记录并投递显示。
///
/// 这里**不能**走 `Registry::log_local_raw`：被动断开时 core 的清理钩子在
/// RX 顺序锁内回调 notifier，再去抢同一把锁会死锁。此时 RX 流水线已经 reset，
/// 直接写原始库并在事件里补一条显示行即可。
fn emit_sys(app: &AppHandle, registry: &Registry, session: &str, text: String) {
    let ts = now_ms();
    let _ = registry.raw_append(session, &[RawRecord::sys(ts, &text)]);
    let line = sys_line_at(ts, text);
    let _ = app.emit(
        "core-rx",
        RxPayload {
            id: session.to_string(),
            lines: vec![line],
            bytes: 0,
        },
    );
}

pub(crate) fn notifier_for(app: &AppHandle, registry: Arc<Registry>, _id: &str) -> Notifier {
    let app = app.clone();
    Arc::new(move |ev: CoreEvent| match ev {
        CoreEvent::Rx(batch) => {
            // 原始字节先落到 SQLite 原始日志库，再交给界面（界面只是显示/裁剪）
            if !batch.raw.is_empty() {
                let _ = registry.raw_append(&batch.session, &batch.raw);
            }
            let _ = app.emit(
                "core-rx",
                RxPayload {
                    id: batch.session,
                    lines: batch.lines,
                    bytes: batch.bytes,
                },
            );
        }
        CoreEvent::Opened { session, info } => {
            let text = format!("已连接：{}", info.label);
            emit_sys(&app, &registry, &session, text);
            let _ = app.emit(
                "conn-opened",
                ConnPayload {
                    id: session,
                    info,
                },
            );
        }
        CoreEvent::Waiting { session, info } => {
            let text = format!("客户端已断开，回到监听中：{}", info.label);
            emit_sys(&app, &registry, &session, text);
            let _ = app.emit(
                "conn-waiting",
                ConnPayload {
                    id: session,
                    info,
                },
            );
        }
        CoreEvent::Closed { session, reason } => {
            let text = format!("连接已关闭：{reason}");
            emit_sys(&app, &registry, &session, text);
            registry.raw_close_auto(&session, now_ms());
            let _ = app.emit(
                "conn-closed",
                ClosedPayload {
                    id: session,
                    reason,
                },
            );
        }
    })
}
