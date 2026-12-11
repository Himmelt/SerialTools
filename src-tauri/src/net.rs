//! 网络：TCP 客户端 / TCP 服务端 / UDP。
//!
//! 三种模式共用同一套会话状态与外发通道；差异集中在 `open_net_core` 的匹配分支：
//! TCP 服务端多一个监听线程，UDP 多一个「最近来源」记录用于 reply-to-source。

use std::io::{ErrorKind, Write};
use std::net::{IpAddr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Deserialize;
use tauri::{AppHandle, State};

use crate::event::{notifier_for, ExitHook, Notice, Notifier};
use crate::io::{auto_close_hook, spawn_reader, spawn_udp_reader};
use crate::state::{
    close_session, session_of, AppState, ConnInfo, LockExt, SharedSession, READ_TIMEOUT_MS,
    SEND_TIMEOUT,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NetConfig {
    pub(crate) mode: String,
    pub(crate) host: String,
    pub(crate) port: u16,
    /// 本地绑定地址；空表示由系统决定（0.0.0.0 / ::）
    #[serde(default)]
    pub(crate) local_host: String,
    /// 本地端口；0 表示由系统自动分配
    #[serde(default)]
    pub(crate) local_port: u16,
    /// UDP：把数据发回最近一次收到包的来源，而不是配置里的对端
    #[serde(default)]
    pub(crate) reply_to_source: bool,
}

struct UdpWriter {
    sock: UdpSocket,
    peer: SocketAddr,
    last_peer: Arc<Mutex<Option<SocketAddr>>>,
    reply_to_source: bool,
}

impl Write for UdpWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let target = if self.reply_to_source {
            self.last_peer.lock_ok().unwrap_or(self.peer)
        } else {
            self.peer
        };
        self.sock.send_to(buf, target)
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn resolve(host: &str, port: u16) -> Result<SocketAddr, String> {
    (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("解析地址失败: {}", e))?
        .next()
        .ok_or_else(|| "无法解析地址".to_string())
}

/// 本地绑定地址：留空则按远端地址族取 0.0.0.0 / ::，端口 0 表示由系统分配。
pub(crate) fn local_bind_addr(remote: &SocketAddr, host: &str, port: u16) -> Result<SocketAddr, String> {
    let host = host.trim();
    if host.is_empty() {
        return Ok(if remote.is_ipv4() {
            SocketAddr::from(([0, 0, 0, 0], port))
        } else {
            SocketAddr::from((Ipv6Addr::UNSPECIFIED, port))
        });
    }
    if let Ok(ip) = host.parse::<IpAddr>() {
        if ip.is_ipv4() != remote.is_ipv4() {
            return Err(format!("本地地址 {} 与远端地址族不一致", host));
        }
        return Ok(SocketAddr::new(ip, port));
    }
    (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("解析本地地址 {} 失败: {}", host, e))?
        .find(|a| a.is_ipv4() == remote.is_ipv4())
        .ok_or_else(|| format!("本地地址 {} 与远端地址族不一致", host))
}

/// TCP 连接：指定了本地 IP 或端口时先 bind 再 connect，否则交给系统选源地址。
fn connect_tcp(remote: SocketAddr, local_host: &str, local_port: u16) -> Result<TcpStream, String> {
    if local_host.trim().is_empty() && local_port == 0 {
        return TcpStream::connect_timeout(&remote, Duration::from_secs(5))
            .map_err(|e| format!("连接 {} 失败: {}", remote, e));
    }

    let bind = local_bind_addr(&remote, local_host, local_port)?;
    let sock = socket2::Socket::new(
        socket2::Domain::for_address(remote),
        socket2::Type::STREAM,
        Some(socket2::Protocol::TCP),
    )
    .map_err(|e| format!("创建套接字失败: {}", e))?;
    sock.bind(&bind.into())
        .map_err(|e| format!("绑定本地地址 {} 失败: {}", bind, e))?;
    sock.connect_timeout(&remote.into(), Duration::from_secs(5))
        .map_err(|e| format!("连接 {} 失败: {}", remote, e))?;
    Ok(sock.into())
}

fn spawn_accept(
    notifier: Notifier,
    listener: TcpListener,
    session: SharedSession,
    listener_stop: Arc<AtomicBool>,
    waiting_info: ConnInfo,
) {
    std::thread::spawn(move || loop {
        if listener_stop.load(Ordering::Relaxed) {
            return;
        }
        match listener.accept() {
            Ok((stream, peer)) => {
                if stream.set_nonblocking(false).is_err() {
                    continue;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_millis(READ_TIMEOUT_MS)));
                let _ = stream.set_write_timeout(Some(SEND_TIMEOUT));
                let reader = match stream.try_clone() {
                    Ok(r) => r,
                    Err(_) => continue,
                };

                let client_stop = Arc::new(AtomicBool::new(false));
                let info = ConnInfo {
                    kind: "tcp-server".into(),
                    label: format!("客户端 {}", peer),
                    waiting: false,
                    local: waiting_info.local.clone(),
                };
                {
                    let mut s = session.lock_ok();
                    if let Some(old) = s.stop.take() {
                        old.store(true, Ordering::Relaxed);
                    }
                    s.stop = Some(client_stop.clone());
                    s.writer = Some(Arc::new(Mutex::new(Box::new(stream) as Box<dyn Write + Send>)));
                    s.info = Some(info.clone());
                }

                // 客户端断开：只要监听还开着且当前会话仍是它，就退回“监听中”
                let hook_session = session.clone();
                let hook_notifier = notifier.clone();
                let hook_listener_stop = listener_stop.clone();
                let hook_client_stop = client_stop.clone();
                let hook_waiting = waiting_info.clone();
                let hook: ExitHook = Box::new(move |_reason| {
                    if hook_listener_stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let mut s = hook_session.lock_ok();
                    let is_current = s
                        .stop
                        .as_ref()
                        .map(|x| Arc::ptr_eq(x, &hook_client_stop))
                        .unwrap_or(false);
                    if !is_current {
                        return;
                    }
                    s.stop = None;
                    s.writer = None;
                    s.info = Some(hook_waiting.clone());
                    drop(s);
                    hook_notifier(Notice::Waiting(hook_waiting));
                });

                spawn_reader(
                    notifier.clone(),
                    Box::new(reader),
                    client_stop,
                    true,
                    Some(hook),
                );
                notifier(Notice::Opened(info));
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(READ_TIMEOUT_MS));
            }
            Err(_) => {
                /* 监听线程异常退出（非用户主动关闭）：清掉后端状态并通知前端，
                   否则界面会一直显示「监听中」，实际已经不再接收连接。 */
                if !listener_stop.load(Ordering::Relaxed) {
                    {
                        let mut s = session.lock_ok();
                        let is_current = s
                            .listener_stop
                            .as_ref()
                            .map(|x| Arc::ptr_eq(x, &listener_stop))
                            .unwrap_or(false);
                        if is_current {
                            s.info = None;
                            s.writer = None;
                            s.stop = None;
                            s.listener_stop = None;
                        }
                    }
                    notifier(Notice::Closed("监听已停止".into()));
                }
                return;
            }
        }
    });
}

pub(crate) fn open_net_core(
    session: &SharedSession,
    notifier: Notifier,
    cfg: NetConfig,
) -> Result<ConnInfo, String> {
    close_session(session);

    match cfg.mode.as_str() {
        "tcp-client" => {
            let addr = resolve(&cfg.host, cfg.port)?;
            let stream = connect_tcp(addr, &cfg.local_host, cfg.local_port)?;
            let _ = stream.set_nodelay(true);
            let _ = stream.set_read_timeout(Some(Duration::from_millis(READ_TIMEOUT_MS)));
            let _ = stream.set_write_timeout(Some(SEND_TIMEOUT));
            let local = stream.local_addr().ok().map(|a| a.to_string());
            let reader = stream.try_clone().map_err(|e| e.to_string())?;
            let stop = Arc::new(AtomicBool::new(false));
            let hook = auto_close_hook(session.clone(), notifier.clone(), stop.clone());
            spawn_reader(notifier, Box::new(reader), stop.clone(), true, Some(hook));

            let info = ConnInfo {
                kind: "tcp-client".into(),
                label: format!("TCP {}", addr),
                waiting: false,
                local,
            };
            let mut s = session.lock_ok();
            s.writer = Some(Arc::new(Mutex::new(Box::new(stream) as Box<dyn Write + Send>)));
            s.stop = Some(stop);
            s.info = Some(info.clone());
            Ok(info)
        }
        "tcp-server" => {
            let bind_host = if cfg.host.trim().is_empty() {
                "0.0.0.0"
            } else {
                cfg.host.trim()
            };
            let listener = TcpListener::bind((bind_host, cfg.port))
                .map_err(|e| format!("监听 {}:{} 失败: {}", bind_host, cfg.port, e))?;
            listener
                .set_nonblocking(true)
                .map_err(|e| e.to_string())?;
            let local = listener.local_addr().ok().map(|a| a.to_string());
            let listener_stop = Arc::new(AtomicBool::new(false));
            let info = ConnInfo {
                kind: "tcp-server".into(),
                label: format!("监听 {}:{}，等待客户端", bind_host, cfg.port),
                waiting: true,
                local,
            };
            spawn_accept(
                notifier,
                listener,
                session.clone(),
                listener_stop.clone(),
                info.clone(),
            );
            let mut s = session.lock_ok();
            s.listener_stop = Some(listener_stop);
            s.info = Some(info.clone());
            Ok(info)
        }
        "udp" => {
            let peer = resolve(&cfg.host, cfg.port)?;
            let bind_host = if cfg.local_host.trim().is_empty() {
                if peer.is_ipv4() { "0.0.0.0" } else { "::" }.to_string()
            } else {
                cfg.local_host.trim().to_string()
            };
            let sock = UdpSocket::bind((bind_host.as_str(), cfg.local_port))
                .map_err(|e| format!("绑定本地地址 {}:{} 失败: {}", bind_host, cfg.local_port, e))?;
            sock.set_read_timeout(Some(Duration::from_millis(READ_TIMEOUT_MS)))
                .map_err(|e| e.to_string())?;
            let local = sock.local_addr().ok().map(|a| a.to_string());
            let last_peer = Arc::new(Mutex::new(None));
            let reader_sock = sock.try_clone().map_err(|e| e.to_string())?;
            let stop = Arc::new(AtomicBool::new(false));
            let hook = auto_close_hook(session.clone(), notifier.clone(), stop.clone());
            spawn_udp_reader(
                notifier,
                reader_sock,
                stop.clone(),
                last_peer.clone(),
                Some(hook),
            );

            let info = ConnInfo {
                kind: "udp".into(),
                label: format!(
                    "UDP {} -> {}",
                    local.clone().unwrap_or_else(|| "?".into()),
                    peer
                ),
                waiting: false,
                local,
            };
            let writer = UdpWriter {
                sock,
                peer,
                last_peer,
                reply_to_source: cfg.reply_to_source,
            };
            let mut s = session.lock_ok();
            s.writer = Some(Arc::new(Mutex::new(Box::new(writer) as Box<dyn Write + Send>)));
            s.stop = Some(stop);
            s.info = Some(info.clone());
            Ok(info)
        }
        other => Err(format!("未知模式: {}", other)),
    }
}

#[tauri::command]
pub fn open_net(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    cfg: NetConfig,
) -> Result<ConnInfo, String> {
    let session = session_of(&state, &id);
    open_net_core(&session, notifier_for(&app, &id), cfg)
}
