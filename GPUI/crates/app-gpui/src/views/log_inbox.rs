//! 跨线程收件箱：数据面事件先落在这里，再由 UI 线程按 16 ms 窗口合并刷新。
//!
//! **为什么需要它**：115200 波特率下 core 每秒能产出上万行，逐行 `cx.notify()`
//! 会把主线程打满。这里让后台线程只做两件事——把行塞进 `Mutex<Vec<LogLine>>`、
//! 置一个「有货」标志并 poke 一次通道；渲染与 `notify` 全部留给 UI 线程，
//! 每个合并窗口只发生一次。
//!
//! poke 用 `AtomicBool` 做了合并：同一窗口内的第 2..n 次投递不会往通道里堆消息，
//! 通道长度因此恒 ≤ 1。

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use gpui_kit::base::async_util::{unbounded, Receiver, Sender};
use serialtools_core::types::LogLine;

/// 线程安全的日志收件箱。
pub struct LogInbox {
    lines: Mutex<Vec<LogLine>>,
    /// 尚未被取走的原始字节数（收发计数用）
    bytes: AtomicUsize,
    /// 通道里是否已经有一个待消费的 poke
    poked: AtomicBool,
    /// 只接收该会话的批次；`None` 表示全部接收
    session: Mutex<Option<String>>,
    poke: Sender<()>,
}

impl LogInbox {
    /// 返回收件箱与 poke 通道的接收端（接收端交给 UI 侧的合并任务）。
    pub fn new() -> (Arc<Self>, Receiver<()>) {
        let (poke, rx) = unbounded();
        let inbox = Arc::new(Self {
            lines: Mutex::new(Vec::new()),
            bytes: AtomicUsize::new(0),
            poked: AtomicBool::new(false),
            session: Mutex::new(None),
            poke,
        });
        (inbox, rx)
    }

    /// 只接收指定会话的批次（`None` = 全部）。
    pub fn set_session(&self, session: Option<String>) {
        *lock(&self.session) = session;
    }

    /// 投递一批行与字节计数。**任意线程可调用**。
    ///
    /// 暂停期间没有可渲染的行，但字节计数仍需让底部收发栏刷新，因此带字节
    /// 计数的批次照常 poke；完全空批次才跳过。
    pub fn push(&self, session: &str, lines: Vec<LogLine>, bytes: usize) {
        {
            let filter = lock(&self.session);
            if let Some(want) = filter.as_deref() {
                if want != session {
                    return;
                }
            }
        }
        if lines.is_empty() && bytes == 0 {
            return;
        }
        self.bytes.fetch_add(bytes, Ordering::AcqRel);
        if !lines.is_empty() {
            lock(&self.lines).extend(lines);
        }
        // 合并 poke：通道里已经有消息时不再投递
        if !self.poked.swap(true, Ordering::AcqRel) {
            let _ = self.poke.try_send(());
        }
    }

    /// 清空尚未渲染的行与字节计数（用户清空日志时使用）。
    pub fn clear(&self) {
        self.poked.store(false, Ordering::Release);
        lock(&self.lines).clear();
        self.bytes.store(0, Ordering::Release);
    }

    /// 取走当前全部行与字节数。**只能在 UI 线程调用**。
    pub fn take(&self) -> (Vec<LogLine>, usize) {
        // 先清标志再取数据：此后到达的投递一定会重新 poke，不会丢唤醒
        self.poked.store(false, Ordering::Release);
        let lines = std::mem::take(&mut *lock(&self.lines));
        let bytes = self.bytes.swap(0, Ordering::AcqRel);
        (lines, bytes)
    }

    /// 收件箱里尚未取走的行数（单测用）。
    #[cfg(test)]
    pub fn pending_lines(&self) -> usize {
        lock(&self.lines).len()
    }
}

/// 互斥锁中毒时继续用里面的数据：收件箱只是缓冲，丢一次比 panic 划算。
fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serialtools_core::types::LineDir;

    fn line(id: u64) -> LogLine {
        LogLine {
            id,
            dir: LineDir::Rx,
            ts: id,
            text: format!("line {id}"),
            hex_text: String::new(),
            eol: None,
        }
    }

    #[test]
    fn take_returns_everything_pushed() {
        let (inbox, _rx) = LogInbox::new();
        inbox.push("s1", vec![line(1), line(2)], 12);
        let (lines, bytes) = inbox.take();
        assert_eq!(lines.len(), 2);
        assert_eq!(bytes, 12);
        assert!(inbox.take().0.is_empty());
    }

    #[test]
    fn empty_batches_do_not_accumulate_lines() {
        let (inbox, _rx) = LogInbox::new();
        inbox.push("s1", Vec::new(), 64);
        assert_eq!(inbox.pending_lines(), 0);
        let (lines, bytes) = inbox.take();
        assert!(lines.is_empty());
        assert_eq!(bytes, 64);
    }

    #[test]
    fn clear_drops_lines_and_pending_bytes() {
        let (inbox, _rx) = LogInbox::new();
        inbox.push("s1", vec![line(1)], 64);
        inbox.clear();
        let (lines, bytes) = inbox.take();
        assert!(lines.is_empty());
        assert_eq!(bytes, 0);
    }

    #[test]
    fn session_filter_drops_foreign_batches() {
        let (inbox, _rx) = LogInbox::new();
        inbox.set_session(Some("s1".into()));
        inbox.push("s2", vec![line(1)], 4);
        assert_eq!(inbox.pending_lines(), 0);
        inbox.push("s1", vec![line(2)], 4);
        assert_eq!(inbox.pending_lines(), 1);
    }

    #[test]
    fn poke_is_coalesced_to_one_message() {
        let (inbox, rx) = LogInbox::new();
        for id in 1..=50 {
            inbox.push("s1", vec![line(id)], 1);
        }
        // 50 次投递只产生 1 条 poke 消息
        assert!(rx.try_recv().is_ok());
        assert!(rx.try_recv().is_err());
        assert_eq!(inbox.pending_lines(), 50);
    }
}
