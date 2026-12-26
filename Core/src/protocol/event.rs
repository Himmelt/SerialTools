//! 事件出口：core → 外壳的唯一通道。
//!
//! 与 Tauri2 版的区别：Tauri2 的 `Notice::Rx` 投的是**原始字节**，断帧与日志行
//! 组装在前端（`framing.ts` + `store.tsx`）完成；这里把断帧、解码、行组装全部
//! 下沉到 core，数据面直接投 `Vec<LogLine>`。外壳只负责渲染，不再碰字节。
//!
//! 事件按频率分两条：
//! - **数据面**（[`CoreEvent::Rx`]）：高频，由外壳的合并定时器批量投递；
//! - **状态面**（其余变体）：低频，连接状态变化时立即投递。

use std::sync::Arc;

use serde::Serialize;

use crate::rawlog::RawRecord;
use crate::types::LogLine;

/// 连接信息：打开成功后回显给界面。
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConnInfo {
    /// `serial` / `tcp-client` / `tcp-server` / `udp`
    pub kind: String,
    /// 展示用标签，如 `COM3 @ 115200`
    pub label: String,
    /// TCP 服务端：已监听但尚无客户端接入
    pub waiting: bool,
    /// 实际绑定的本地地址（端口填 0 时由系统分配，需要回显真实端口）
    pub local: Option<String>,
}

/// 一批日志行。读线程产出的行先攒在 core 的缓冲里，
/// 由外壳按帧节奏取走，避免逐行跨线程投递。
#[derive(Clone, Debug)]
pub struct RxBatch {
    pub session: String,
    pub lines: Vec<LogLine>,
    /// 这一批的原始字节数，用于界面上的收发计数
    pub bytes: usize,
    /// 这一批产生的原始记录（RX，含暂停期间的数据），供原始日志库落盘；
    /// 与 `lines` 分离，因为续写行会覆盖显示但原始字节必须完整保留。
    pub raw: Vec<RawRecord>,
}

#[derive(Clone, Debug)]
pub enum CoreEvent {
    /// 数据面：一批已组装好的日志行
    Rx(RxBatch),
    /// 连接已建立（串口 / TCP 客户端 / UDP / TCP 服务端有客户端接入）
    Opened { session: String, info: ConnInfo },
    /// TCP 服务端：客户端断开后回到「监听中」
    Waiting { session: String, info: ConnInfo },
    /// 连接已断开，附带原因
    Closed { session: String, reason: String },
}

/// 后台线程只通过它通知外壳；测试里换成 mpsc 通道即可驱动同一套连接逻辑，
/// 不需要任何 UI 运行时。
pub type Notifier = Arc<dyn Fn(CoreEvent) + Send + Sync>;

/// 读线程退出时的清理钩子（被动断开兜底）。
pub type ExitHook = Box<dyn FnOnce(Option<String>) + Send + 'static>;

/// 把 `CoreEvent` 包装成带会话 id 的 `Notifier`，供打开连接时传入。
pub fn notifier_for<F>(session: &str, sink: F) -> Notifier
where
    F: Fn(CoreEvent) + Send + Sync + 'static,
{
    let _ = session;
    Arc::new(sink)
}
