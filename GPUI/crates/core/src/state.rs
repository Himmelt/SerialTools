//! 会话内部状态、锁辅助与收发常量。
//!
//! 这里是 `Registry` 背后的可变状态：每个会话一条 [`SessionState`]，
//! 连接句柄、停止标志、接收选项与断帧流水线都挂在这一个 `Mutex` 上，
//! 关键区只做「取句柄 / 跑流水线」，真正的写盘与事件投递都在锁外完成。

use std::io::Write;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use crate::event::{ConnInfo, Notifier};
use crate::lines::RxPipeline;
use crate::types::RecvOptions;

/// 读超时：串口 / TCP / UDP 统一用它，既保证 `close` 能及时生效，
/// 也让「静默间隔断帧」的定时收尾有机会在两次读之间触发。
pub(crate) const READ_TIMEOUT_MS: u64 = 50;
/// 发送超时：写不进去（对端不收）时最多等这么久，避免界面无限期挂起。
pub(crate) const SEND_TIMEOUT: Duration = Duration::from_secs(5);

/// 获取锁并忽略「中毒」：某个持锁线程 panic 后，锁会进入中毒状态，
/// 若继续用 `lock().unwrap()`，之后每次加锁都会再次 panic，导致整个应用连锁崩溃。
/// 这里统一取回内部数据继续用——串口工具的状态即使某一刻不一致，也远好过直接崩掉。
pub(crate) trait LockExt<T> {
    fn lock_ok(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn lock_ok(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}

pub(crate) type Writer = Arc<Mutex<Box<dyn Write + Send>>>;
pub(crate) type SharedSession = Arc<Mutex<SessionState>>;

/// 单个会话的运行时状态。日志行**不**放这里——它们随批次投给外壳。
#[derive(Default)]
pub(crate) struct SessionState {
    pub(crate) id: String,
    /// 外发通道（串口 / TCP / UDP）
    pub(crate) writer: Option<Writer>,
    /// 当前数据通道读取线程的停止标志
    pub(crate) stop: Option<Arc<AtomicBool>>,
    /// TCP 服务端监听线程的停止标志，与数据通道互不影响
    pub(crate) listener_stop: Option<Arc<AtomicBool>>,
    pub(crate) info: Option<ConnInfo>,
    /// 打开连接时传入的事件出口；之后规则变更、关闭连接时的残余收帧也要用它
    pub(crate) notifier: Option<Notifier>,
    pub(crate) recv: RecvOptions,
    /// 断帧 + 解码 + 行组装流水线
    pub(crate) rx: RxPipeline,
    /// 串行化 RX 批次的组装与投递，保证暂停恢复批次不会被新数据越过。
    pub(crate) rx_order: Arc<Mutex<()>>,
}

pub(crate) fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 断开该会话的数据通道与监听线程；保留会话条目本身。
pub(crate) fn close_session(session: &SharedSession) {
    let mut s = session.lock_ok();
    if let Some(stop) = s.stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    if let Some(stop) = s.listener_stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    s.writer = None;
    s.info = None;
}
