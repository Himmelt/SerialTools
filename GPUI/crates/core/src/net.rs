//! 网络：TCP 客户端 / TCP 服务端 / UDP。
//!
//! 三种模式共用同一套会话状态与外发通道；差异集中在 `open_net_core` 的匹配分支：
//! TCP 服务端多一个监听线程，UDP 多一个「最近来源」记录用于 reply-to-source。

use std::io::{ErrorKind, Write};
use std::net::{IpAddr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::event::{ConnInfo, CoreEvent, ExitHook, Notifier};
use crate::io::{auto_close_hook, spawn_reader, spawn_udp_reader};
use crate::state::{close_session, LockExt, SharedSession, READ_TIMEOUT_MS, SEND_TIMEOUT};
use crate::types::{NetMode, NetParams};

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

impl NetParams {
    /// 在发起实际连接前校验网络参数（IP 字面量格式、必填地址、地址族一致性）。
    ///
    /// 主机名（如 `localhost` / `example.com`）不做 DNS 解析，交给连接阶段；
    /// 但形似 IP 的输入（纯数字与点、或含冒号）一旦不能解析为合法 IP 会立即报错，
    /// 避免像 `127.0.0.` 这类输入进入「连接中…」后再长时间等待。
    pub fn validate(&self) -> Result<(), String> {
        let host = self.host.trim();
        let host_required = matches!(self.mode, NetMode::TcpClient | NetMode::Udp);
        let remote_ip = if host.is_empty() {
            if host_required {
                return Err("远端 IP 不能为空".into());
            }
            None
        } else {
            let ip = host.parse::<IpAddr>().ok();
            if ip.is_none() {
                let looks_v4 = host.chars().all(|c| c.is_ascii_digit() || c == '.');
                let looks_v6 = host.contains(':');
                if looks_v4 || looks_v6 {
                    let label = if self.mode == NetMode::TcpServer {
                        "监听地址"
                    } else {
                        "远端 IP"
                    };
                    return Err(format!("{label} 格式不正确：{host}"));
                }
            }
            ip
        };

        let local = self.local_host.trim();
        if !local.is_empty() {
            let local_ip = local
                .parse::<IpAddr>()
                .map_err(|_| format!("本地 IP 格式不正确：{local}"))?;
            if let Some(remote_ip) = remote_ip {
                if remote_ip.is_ipv4() != local_ip.is_ipv4() {
                    return Err("本地 IP 与远端 IP 地址族不一致".into());
                }
            }
        }
        Ok(())
    }
}

pub(crate) fn resolve(host: &str, port: u16) -> Result<SocketAddr, String> {
    (host, port)
        .to_socket_addrs()
        .map_err(|e| format!("解析地址失败: {}", e))?
        .next()
        .ok_or_else(|| "无法解析地址".to_string())
}

/// 本地绑定地址：留空则按远端地址族取 0.0.0.0 / ::，端口 0 表示由系统分配。
pub(crate) fn local_bind_addr(
    remote: &SocketAddr,
    host: &str,
    port: u16,
) -> Result<SocketAddr, String> {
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
    session: SharedSession,
    notifier: Notifier,
    listener: TcpListener,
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
                    s.writer = Some(Arc::new(Mutex::new(
                        Box::new(stream) as Box<dyn Write + Send>
                    )));
                    s.info = Some(info.clone());
                }

                // 客户端断开：只要监听还开着且当前会话仍是它，就退回「监听中」
                let hook_session = session.clone();
                let hook_notifier = notifier.clone();
                let hook_listener_stop = listener_stop.clone();
                let hook_client_stop = client_stop.clone();
                let hook_waiting = waiting_info.clone();
                let hook: ExitHook = Box::new(move |_reason| {
                    if hook_listener_stop.load(Ordering::Relaxed) {
                        return;
                    }
                    let id = {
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
                        s.id.clone()
                    };
                    hook_notifier(CoreEvent::Waiting {
                        session: id,
                        info: hook_waiting,
                    });
                });

                spawn_reader(
                    session.clone(),
                    notifier.clone(),
                    Box::new(reader),
                    client_stop,
                    true,
                    Some(hook),
                );
                notifier(CoreEvent::Opened {
                    session: session.lock_ok().id.clone(),
                    info,
                });
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(READ_TIMEOUT_MS));
            }
            Err(_) => {
                /* 监听线程异常退出（非用户主动关闭）：清掉后端状态并通知外壳，
                否则界面会一直显示「监听中」，实际已经不再接收连接。 */
                if !listener_stop.load(Ordering::Relaxed) {
                    let id = {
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
                        s.id.clone()
                    };
                    notifier(CoreEvent::Closed {
                        session: id,
                        reason: "监听已停止".into(),
                    });
                }
                return;
            }
        }
    });
}

pub(crate) fn open_net_core(
    session: &SharedSession,
    notifier: Notifier,
    cfg: &NetParams,
) -> Result<ConnInfo, String> {
    cfg.validate()?;
    close_session(session);

    let info = match cfg.mode {
        NetMode::TcpClient => {
            let addr = resolve(&cfg.host, cfg.port)?;
            let stream = connect_tcp(addr, &cfg.local_host, cfg.local_port)?;
            let _ = stream.set_nodelay(true);
            let _ = stream.set_read_timeout(Some(Duration::from_millis(READ_TIMEOUT_MS)));
            let _ = stream.set_write_timeout(Some(SEND_TIMEOUT));
            let local = stream.local_addr().ok().map(|a| a.to_string());
            let reader = stream.try_clone().map_err(|e| e.to_string())?;
            let stop = Arc::new(AtomicBool::new(false));
            let hook = auto_close_hook(session.clone(), notifier.clone(), stop.clone());
            spawn_reader(
                session.clone(),
                notifier.clone(),
                Box::new(reader),
                stop.clone(),
                true,
                Some(hook),
            );

            let info = ConnInfo {
                kind: "tcp-client".into(),
                label: format!("TCP {}", addr),
                waiting: false,
                local,
            };
            let mut s = session.lock_ok();
            s.writer = Some(Arc::new(Mutex::new(
                Box::new(stream) as Box<dyn Write + Send>
            )));
            s.stop = Some(stop);
            s.info = Some(info.clone());
            info
        }
        NetMode::TcpServer => {
            let bind_host = if cfg.host.trim().is_empty() {
                "0.0.0.0"
            } else {
                cfg.host.trim()
            };
            let listener = TcpListener::bind((bind_host, cfg.port))
                .map_err(|e| format!("监听 {}:{} 失败: {}", bind_host, cfg.port, e))?;
            listener.set_nonblocking(true).map_err(|e| e.to_string())?;
            let local = listener.local_addr().ok().map(|a| a.to_string());
            let listener_stop = Arc::new(AtomicBool::new(false));
            let info = ConnInfo {
                kind: "tcp-server".into(),
                label: format!("监听 {}:{}，等待客户端", bind_host, cfg.port),
                waiting: true,
                local,
            };
            spawn_accept(
                session.clone(),
                notifier.clone(),
                listener,
                listener_stop.clone(),
                info.clone(),
            );
            let mut s = session.lock_ok();
            s.listener_stop = Some(listener_stop);
            s.info = Some(info.clone());
            info
        }
        NetMode::Udp => {
            let peer = resolve(&cfg.host, cfg.port)?;
            let bind_host = if cfg.local_host.trim().is_empty() {
                if peer.is_ipv4() { "0.0.0.0" } else { "::" }.to_string()
            } else {
                cfg.local_host.trim().to_string()
            };
            let sock = UdpSocket::bind((bind_host.as_str(), cfg.local_port)).map_err(|e| {
                format!("绑定本地地址 {}:{} 失败: {}", bind_host, cfg.local_port, e)
            })?;
            sock.set_read_timeout(Some(Duration::from_millis(READ_TIMEOUT_MS)))
                .map_err(|e| e.to_string())?;
            let local = sock.local_addr().ok().map(|a| a.to_string());
            let last_peer = Arc::new(Mutex::new(None));
            let reader_sock = sock.try_clone().map_err(|e| e.to_string())?;
            let stop = Arc::new(AtomicBool::new(false));
            let hook = auto_close_hook(session.clone(), notifier.clone(), stop.clone());
            spawn_udp_reader(
                session.clone(),
                notifier.clone(),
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
            s.writer = Some(Arc::new(Mutex::new(
                Box::new(writer) as Box<dyn Write + Send>
            )));
            s.stop = Some(stop);
            s.info = Some(info.clone());
            info
        }
    };

    session.lock_ok().notifier = Some(notifier);
    Ok(info)
}
