//! 数据通道的读线程与写侧。
//!
//! 串口、TCP、UDP 共用同一套收字节 → 切帧 → 通知前端的流程；
//! 发送侧统一成「写 + 尽力 flush + 超时」，避免对端不收时界面无限期挂起。

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::Duration;

use tauri::State;

use crate::event::{ExitHook, Notice, Notifier, RxEvent};
use crate::state::{
    now_ms, session_of, AppState, LockExt, SharedSession, SEND_TIMEOUT,
};

pub(crate) fn spawn_reader(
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
                }
                Ok(n) => notifier(Notice::Rx(RxEvent {
                    data: buf[..n].to_vec(),
                    ts: now_ms(),
                })),
                Err(e) => match e.kind() {
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted => continue,
                    _ => break Some(e.to_string()),
                },
            }
        };
        match on_exit {
            Some(hook) => hook(reason),
            None => {
                if let Some(r) = reason {
                    notifier(Notice::Closed(r));
                }
            }
        }
    });
}

pub(crate) fn spawn_udp_reader(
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
                    notifier(Notice::Rx(RxEvent {
                        data: buf[..n].to_vec(),
                        ts: now_ms(),
                    }));
                }
                Err(e) => match e.kind() {
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted => continue,
                    _ => break Some(e.to_string()),
                },
            }
        };
        if !stop.load(Ordering::Relaxed) {
            match on_exit {
                Some(hook) => hook(reason),
                None => {
                    if let Some(r) = reason {
                        notifier(Notice::Closed(r));
                    }
                }
            }
        }
    });
}

/// 数据通道「被动断开」（对端关闭 / 读错误）时的兜底清理钩子。
///
/// 之前 tcp-client / 串口 / UDP 被动断开时只发 `conn-closed` 让前端把状态改成 idle，
/// 后端 session.info 却一直保留；而退出检查 `open_session_count` 正是按 `info.is_some()`
/// 计数的，于是出现「两端都显示已关闭、退出却仍提示有未关闭接口」的状态不一致。
///
/// 这里在断开时同步清空 info/writer/stop，让后端状态与前端显示一致。
/// `is_current` 校验保证不会误清「断开后才建立的新连接」的状态。
pub(crate) fn auto_close_hook(
    session: SharedSession,
    notifier: Notifier,
    own_stop: Arc<AtomicBool>,
) -> ExitHook {
    Box::new(move |reason| {
        {
            let mut s = session.lock_ok();
            let is_current = s
                .stop
                .as_ref()
                .map(|x| Arc::ptr_eq(x, &own_stop))
                .unwrap_or(false);
            if is_current {
                s.info = None;
                s.writer = None;
                s.stop = None;
            }
        }
        if let Some(r) = reason {
            notifier(Notice::Closed(r));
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

#[tauri::command]
pub async fn send_data(
    state: State<'_, AppState>,
    id: String,
    data: Vec<u8>,
) -> Result<usize, String> {
    let session = session_of(&state, &id);
    tauri::async_runtime::spawn_blocking(move || send_core(&session, data))
        .await
        .map_err(|e| e.to_string())?
}
