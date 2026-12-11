//! 事件出口：后台线程 → 前端的唯一通道。
//!
//! 线程里不直接 `emit`，而是调用 `Notifier`；测试时把它换成 mpsc 通道，
//! 就能用同一套连接逻辑做环回断言，不需要 Tauri 运行时。

use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Emitter};

use crate::state::ConnInfo;

#[derive(Clone, Serialize)]
pub(crate) struct RxEvent {
    pub(crate) data: Vec<u8>,
    pub(crate) ts: u64,
}

/// 后台线程只通过它通知前端；测试里换成通道即可驱动同一套连接逻辑。
pub(crate) enum Notice {
    Rx(RxEvent),
    Opened(ConnInfo),
    Closed(String),
    /// TCP 服务端：客户端断开后回到“监听中”
    Waiting(ConnInfo),
}

pub(crate) type Notifier = Arc<dyn Fn(Notice) + Send + Sync>;
pub(crate) type ExitHook = Box<dyn FnOnce(Option<String>) + Send + 'static>;

/// 事件载荷都带会话 id，前端据此把数据分发到对应选项卡。
#[derive(Clone, Serialize)]
struct RxPayload {
    id: String,
    data: Vec<u8>,
    ts: u64,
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

pub(crate) fn notifier_for(app: &AppHandle, id: &str) -> Notifier {
    let app = app.clone();
    let id = id.to_string();
    Arc::new(move |n| match n {
        Notice::Rx(e) => {
            let _ = app.emit(
                "rx",
                RxPayload {
                    id: id.clone(),
                    data: e.data,
                    ts: e.ts,
                },
            );
        }
        Notice::Opened(i) => {
            let _ = app.emit(
                "conn-opened",
                ConnPayload {
                    id: id.clone(),
                    info: i,
                },
            );
        }
        Notice::Closed(s) => {
            let _ = app.emit(
                "conn-closed",
                ClosedPayload {
                    id: id.clone(),
                    reason: s,
                },
            );
        }
        Notice::Waiting(i) => {
            let _ = app.emit(
                "conn-waiting",
                ConnPayload {
                    id: id.clone(),
                    info: i,
                },
            );
        }
    })
}
