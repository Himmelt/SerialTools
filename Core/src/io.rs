//! 数据通道的读线程与写侧。
//!
//! 串口、TCP、UDP 共用同一套「收字节 → 断帧成行 → 通知外壳」的流程；
//! 发送侧统一成「写 + 尽力 flush + 超时」，避免对端不收时界面无限期挂起。
//!
//! 与 Tauri2 版的差别：读线程不再投原始字节，而是投已组装好的 [`RxBatch`]
//! （断帧 / 解码在 [`crate::lines::RxPipeline`] 里完成）。
//! 关键区只在会话锁内跑流水线，事件投递一律在锁外进行，
//! 避免外壳在回调里反查 `Registry` 时死锁。

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use crate::event::{CoreEvent, ExitHook, Notifier, RxBatch};
use crate::frame::FrameSource;
use crate::state::{now_ms, LockExt, SharedSession, SEND_TIMEOUT};
use crate::types::LogLine;

/// 读线程每读一次就把字节喂给流水线并投递一批；`bytes` 是这一批的原始字节数。
fn feed(session: &SharedSession, notifier: &Notifier, bytes: &[u8]) {
    let rx_order = session.lock_ok().rx_order.clone();
    let _rx_guard = rx_order.lock_ok();
    let ts = now_ms();
    let (id, lines, n, raw) = {
        let mut guard = session.lock_ok();
        let s = &mut *guard;
        let mut lines = Vec::new();
        let mut raw = Vec::new();
        let n = s.rx.feed_raw(bytes, ts, &s.recv, &mut lines, &mut raw);
        (s.id.clone(), lines, n, raw)
    };
    notifier(CoreEvent::Rx(RxBatch {
        session: id,
        lines,
        bytes: n,
        raw,
    }));
}

/// 两次读之间的空档：间隔断帧到点则收尾。返回是否投递了行。
fn tick(session: &SharedSession, notifier: &Notifier) {
    let rx_order = session.lock_ok().rx_order.clone();
    let _rx_guard = rx_order.lock_ok();
    let now = now_ms();
    let (id, lines, raw) = {
        let mut guard = session.lock_ok();
        let s = &mut *guard;
        let mut lines = Vec::new();
        let mut raw = Vec::new();
        s.rx.tick_raw(now, &s.recv, &mut lines, &mut raw);
        (s.id.clone(), lines, raw)
    };
    if !lines.is_empty() || !raw.is_empty() {
        notifier(CoreEvent::Rx(RxBatch {
            session: id,
            lines,
            // 残余字节在读入时已计过数，这里不重复计
            bytes: 0,
            raw,
        }));
    }
}

/// 读线程退出：先把残余字节收成一帧（仅当自己仍是当前连接），再走清理钩子。
fn finish(
    session: &SharedSession,
    notifier: &Notifier,
    own_stop: &Arc<AtomicBool>,
    on_exit: Option<ExitHook>,
    reason: Option<String>,
) {
    let rx_order = session.lock_ok().rx_order.clone();
    let _rx_guard = rx_order.lock_ok();
    let (id, residue, raw) = {
        let mut guard = session.lock_ok();
        let s = &mut *guard;
        let id = s.id.clone();
        let is_current = s
            .stop
            .as_ref()
            .map(|x| Arc::ptr_eq(x, own_stop))
            .unwrap_or(false);
        if !is_current {
            (id, Vec::new(), Vec::new())
        } else {
            let mut lines: Vec<LogLine> = Vec::new();
            let mut raw = Vec::new();
            s.rx.flush_residue_raw(&s.recv, FrameSource::Close, &mut lines, &mut raw);
            s.rx.reset();
            (id, lines, raw)
        }
    };
    if !residue.is_empty() || !raw.is_empty() {
        notifier(CoreEvent::Rx(RxBatch {
            session: id.clone(),
            lines: residue,
            bytes: 0,
            raw,
        }));
    }
    match on_exit {
        Some(hook) => hook(reason),
        None => {
            if let Some(r) = reason {
                notifier(CoreEvent::Closed {
                    session: id,
                    reason: r,
                });
            }
        }
    }
}

pub(crate) fn spawn_reader(
    session: SharedSession,
    notifier: Notifier,
    mut reader: Box<dyn Read + Send>,
    stop: Arc<AtomicBool>,
    eof_means_closed: bool,
    on_exit: Option<ExitHook>,
) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        let reason = loop {
            if stop.load(Ordering::Relaxed) {
                break None;
            }
            match reader.read(&mut buf) {
                Ok(0) => {
                    if eof_means_closed {
                        break Some("对端已关闭连接".to_string());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                    tick(&session, &notifier);
                }
                Ok(n) => feed(&session, &notifier, &buf[..n]),
                Err(e) => match e.kind() {
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted => {
                        tick(&session, &notifier)
                    }
                    _ => break Some(e.to_string()),
                },
            }
        };
        finish(&session, &notifier, &stop, on_exit, reason);
    });
}

pub(crate) fn spawn_udp_reader(
    session: SharedSession,
    notifier: Notifier,
    sock: UdpSocket,
    stop: Arc<AtomicBool>,
    last_peer: Arc<Mutex<Option<SocketAddr>>>,
    on_exit: Option<ExitHook>,
) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 65535];
        let reason = loop {
            if stop.load(Ordering::Relaxed) {
                break None;
            }
            match sock.recv_from(&mut buf) {
                Ok((n, peer)) => {
                    *last_peer.lock_ok() = Some(peer);
                    feed(&session, &notifier, &buf[..n]);
                }
                Err(e) => match e.kind() {
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted => {
                        tick(&session, &notifier)
                    }
                    _ => break Some(e.to_string()),
                },
            }
        };
        if !stop.load(Ordering::Relaxed) {
            finish(&session, &notifier, &stop, on_exit, reason);
        }
    });
}

/// 数据通道「被动断开」（对端关闭 / 读错误）时的兜底清理钩子。
///
/// 被动断开时必须同步清空 info/writer/stop，否则界面已显示「已关闭」，
/// 退出检查 `open_count` 却仍按 `info.is_some()` 把它算作未关闭接口。
/// `is_current` 校验保证不会误清「断开后才建立的新连接」的状态。
pub(crate) fn auto_close_hook(
    session: SharedSession,
    notifier: Notifier,
    own_stop: Arc<AtomicBool>,
) -> ExitHook {
    Box::new(move |reason| {
        let id = {
            let mut s = session.lock_ok();
            let is_current = s
                .stop
                .as_ref()
                .map(|x| Arc::ptr_eq(x, &own_stop))
                .unwrap_or(false);
            if !is_current {
                // 已被新连接取代：既不清状态，也不报「已关闭」，否则会把新连接误显示成断开
                return;
            }
            s.info = None;
            s.writer = None;
            s.stop = None;
            s.id.clone()
        };
        if let Some(r) = reason {
            notifier(CoreEvent::Closed {
                session: id,
                reason: r,
            });
        }
    })
}

/// 写出并等待结果；写不进去（对端不收）时最多等 SEND_TIMEOUT，避免界面无限期挂起。
pub(crate) fn send_core(session: &SharedSession, data: Vec<u8>) -> Result<usize, String> {
    let (writer, waiting) = {
        let s = session.lock_ok();
        (
            s.writer.clone(),
            s.info.as_ref().map(|i| i.waiting).unwrap_or(false),
        )
    };
    if waiting {
        return Err("尚未有客户端接入".into());
    }
    let writer = writer.ok_or("尚未建立连接")?;

    let len = data.len();
    let (tx, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let result = match writer.try_lock() {
            Ok(mut w) => match w.write_all(&data) {
                Ok(()) => {
                    // 串口在 Windows 上对 COM 句柄调 FlushFileBuffers 会返回
                    // ERROR_INVALID_FUNCTION(1)，但数据已经交给驱动了。没有缓冲层，
                    // flush 只是尽力而为，不能因此把一次成功的发送判成失败。
                    let _ = w.flush();
                    Ok(len)
                }
                Err(e) => Err(e),
            },
            Err(_) => Err(std::io::Error::new(
                ErrorKind::WouldBlock,
                "上一次发送尚未完成",
            )),
        };
        let _ = tx.send(result);
    });

    match rx.recv_timeout(SEND_TIMEOUT) {
        Ok(Ok(n)) => Ok(n),
        Ok(Err(e)) => Err(e.to_string()),
        Err(_) => Err("发送超时：对端长时间未接收数据".into()),
    }
}
