#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{IpAddr, Ipv6Addr, SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

// ---------------------------------------------------------------- state

/// 获取锁并忽略「中毒」：某个持锁线程 panic 后，锁会进入中毒状态，
/// 若继续用 `lock().unwrap()`，之后每次加锁都会再次 panic，导致整个应用连锁崩溃。
/// 这里统一取回内部数据继续用——串口工具的状态即使某一刻不一致，也远好过直接崩掉。
trait LockExt<T> {
    fn lock_ok(&self) -> std::sync::MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn lock_ok(&self) -> std::sync::MutexGuard<'_, T> {
        self.lock().unwrap_or_else(|e| e.into_inner())
    }
}

type Writer = Arc<Mutex<Box<dyn Write + Send>>>;
type SharedSession = Arc<Mutex<Session>>;

const READ_TIMEOUT_MS: u64 = 50;
const SEND_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Clone, Serialize)]
struct ConnInfo {
    kind: String,
    label: String,
    /// TCP 服务端：已监听但尚无客户端接入
    #[serde(default)]
    waiting: bool,
    /// 实际绑定的本地地址（端口填 0 时由系统分配，需要回显真实端口）
    #[serde(default)]
    local: Option<String>,
}

#[derive(Default)]
struct Session {
    writer: Option<Writer>,
    /// 当前数据通道（串口 / TCP 连接 / UDP）的读取线程停止标志
    stop: Option<Arc<AtomicBool>>,
    /// TCP 服务端监听线程的停止标志，与数据通道互不影响
    listener_stop: Option<Arc<AtomicBool>>,
    info: Option<ConnInfo>,
}

#[derive(Serialize, Deserialize, Clone)]
#[serde(default)]
struct ExtCommand {
    id: String,
    group: String,
    name: String,
    text: String,
    hex: bool,
    checked: bool,
    eol: String,
}

impl Default for ExtCommand {
    fn default() -> Self {
        ExtCommand {
            id: String::new(),
            group: "默认".into(),
            name: String::new(),
            text: String::new(),
            hex: false,
            checked: true,
            eol: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Default)]
#[serde(default)]
struct AppConfig {
    commands: Vec<ExtCommand>,
    settings: serde_json::Value,
}

struct AppState {
    /// 多会话：前端每个选项卡一个 id，各自独立持有连接、日志与计数
    sessions: Mutex<HashMap<String, SharedSession>>,
    config: Mutex<AppConfig>,
    config_path: Mutex<Option<PathBuf>>,
    /// 每会话的落盘日志句柄：auto 为随连接自动记录的文件（重开串口时重建），
    /// record 为「录制」产生的独立文件。
    /// 外层锁只用于查/建条目，实际写盘各自持有内层锁，避免一个会话的慢盘拖住其他会话。
    logs: Mutex<HashMap<String, Arc<Mutex<SessionLog>>>>,
}

#[derive(Default)]
struct SessionLog {
    auto: Option<std::fs::File>,
    auto_path: Option<PathBuf>,
    record: Option<std::fs::File>,
    record_path: Option<PathBuf>,
}

fn session_of(state: &AppState, id: &str) -> SharedSession {
    let mut map = state.sessions.lock_ok();
    map.entry(id.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(Session::default())))
        .clone()
}

/// 取（必要时创建）某会话的日志条目。外层锁只持有到 clone 完成，
/// 写盘时只锁该会话自己的内层锁，不同会话之间互不阻塞。
fn log_of(state: &AppState, id: &str) -> Arc<Mutex<SessionLog>> {
    let mut map = state.logs.lock_ok();
    map.entry(id.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(SessionLog::default())))
        .clone()
}

/// 只读取已存在的日志条目（不创建），用于导出/定位这类不该产生副作用的操作。
fn existing_log(state: &AppState, id: &str) -> Option<Arc<Mutex<SessionLog>>> {
    state.logs.lock_ok().get(id).cloned()
}

#[derive(Clone, Serialize)]
struct RxEvent {
    data: Vec<u8>,
    ts: u64,
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

// ---------------------------------------------------------------- 事件出口

/// 后台线程只通过它通知前端；测试里换成通道即可驱动同一套连接逻辑。
enum Notice {
    Rx(RxEvent),
    Opened(ConnInfo),
    Closed(String),
    /// TCP 服务端：客户端断开后回到“监听中”
    Waiting(ConnInfo),
}

type Notifier = Arc<dyn Fn(Notice) + Send + Sync>;
type ExitHook = Box<dyn FnOnce(Option<String>) + Send + 'static>;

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

fn notifier_for(app: &AppHandle, id: &str) -> Notifier {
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

// ---------------------------------------------------------------- reader

fn spawn_reader(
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

fn spawn_udp_reader(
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

fn close_session(session: &SharedSession) {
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

/// 数据通道「被动断开」（对端关闭 / 读错误）时的兜底清理钩子。
///
/// 之前 tcp-client / 串口 / UDP 被动断开时只发 `conn-closed` 让前端把状态改成 idle，
/// 后端 session.info 却一直保留；而退出检查 `open_session_count` 正是按 `info.is_some()`
/// 计数的，于是出现「两端都显示已关闭、退出却仍提示有未关闭接口」的状态不一致。
///
/// 这里在断开时同步清空 info/writer/stop，让后端状态与前端显示一致。
/// `is_current` 校验保证不会误清「断开后才建立的新连接」的状态。
fn auto_close_hook(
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

// ---------------------------------------------------------------- serial

#[derive(Serialize)]
struct PortItem {
    name: String,
    /// 可读名称，如 USB-SERIAL CH340
    desc: String,
    /// 悬停详情：VID/PID、厂商、序列号
    detail: String,
}

/// 常见 USB 转串口芯片对照；系统没报产品名时兜底。
fn usb_chip_name(vid: u16, pid: u16) -> Option<&'static str> {
    Some(match (vid, pid) {
        (0x1A86, 0x7523) => "CH340",
        (0x1A86, 0x5523) => "CH341",
        (0x1A86, 0x7522) => "CH9102",
        (0x10C4, 0xEA60) => "CP210x",
        (0x0403, 0x6001) => "FT232",
        (0x067B, 0x2303) => "PL2303",
        _ => return None,
    })
}

#[tauri::command]
fn list_ports() -> Result<Vec<PortItem>, String> {
    let ports = serialport::available_ports().map_err(|e| e.to_string())?;
    Ok(ports
        .into_iter()
        .map(|p| {
            let mut detail = String::new();
            let desc = match &p.port_type {
                serialport::SerialPortType::UsbPort(u) => {
                    detail = format!("USB VID:{:04X} PID:{:04X}", u.vid, u.pid);
                    if let Some(m) = &u.manufacturer {
                        detail.push_str(&format!(" · {m}"));
                    }
                    if let Some(sn) = &u.serial_number {
                        detail.push_str(&format!(" · SN {sn}"));
                    }
                    // 优先用系统报的产品名（Windows 一般是 USB-SERIAL CH340 这类），
                    // 其次查常见芯片对照表，最后才笼统标 USB 串口。
                    u.product
                        .clone()
                        .or_else(|| usb_chip_name(u.vid, u.pid).map(str::to_string))
                        .unwrap_or_else(|| "USB 串口".into())
                }
                serialport::SerialPortType::PciPort => "PCI".into(),
                serialport::SerialPortType::BluetoothPort => "Bluetooth".into(),
                _ => String::new(),
            };
            PortItem {
                name: p.port_name,
                desc,
                detail,
            }
        })
        .collect())
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SerialConfig {
    port: String,
    baud: u32,
    data_bits: u8,
    parity: String,
    stop_bits: u8,
    flow: String,
}

fn open_serial_core(
    session: &SharedSession,
    notifier: Notifier,
    cfg: SerialConfig,
) -> Result<ConnInfo, String> {
    close_session(session);

    let data_bits = match cfg.data_bits {
        5 => serialport::DataBits::Five,
        6 => serialport::DataBits::Six,
        7 => serialport::DataBits::Seven,
        _ => serialport::DataBits::Eight,
    };
    let parity = match cfg.parity.as_str() {
        "odd" => serialport::Parity::Odd,
        "even" => serialport::Parity::Even,
        _ => serialport::Parity::None,
    };
    let stop_bits = match cfg.stop_bits {
        2 => serialport::StopBits::Two,
        _ => serialport::StopBits::One,
    };
    let flow = match cfg.flow.as_str() {
        "software" => serialport::FlowControl::Software,
        "hardware" => serialport::FlowControl::Hardware,
        _ => serialport::FlowControl::None,
    };

    let port = serialport::new(&cfg.port, cfg.baud)
        .data_bits(data_bits)
        .parity(parity)
        .stop_bits(stop_bits)
        .flow_control(flow)
        .timeout(Duration::from_millis(READ_TIMEOUT_MS))
        .open()
        .map_err(|e| format!("打开 {} 失败: {}", cfg.port, e))?;

    let reader = port.try_clone().map_err(|e| e.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    let hook = auto_close_hook(session.clone(), notifier.clone(), stop.clone());
    spawn_reader(notifier, Box::new(reader), stop.clone(), false, Some(hook));

    let info = ConnInfo {
        kind: "serial".into(),
        label: format!("{} @ {}", cfg.port, cfg.baud),
        waiting: false,
        local: None,
    };
    let mut s = session.lock_ok();
    s.writer = Some(Arc::new(Mutex::new(Box::new(port) as Box<dyn Write + Send>)));
    s.stop = Some(stop);
    s.info = Some(info.clone());
    Ok(info)
}

#[tauri::command]
fn open_serial(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    cfg: SerialConfig,
) -> Result<ConnInfo, String> {
    let session = session_of(&state, &id);
    open_serial_core(&session, notifier_for(&app, &id), cfg)
}

// ---------------------------------------------------------------- network

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct NetConfig {
    mode: String,
    host: String,
    port: u16,
    /// 本地绑定地址；空表示由系统决定（0.0.0.0 / ::）
    #[serde(default)]
    local_host: String,
    /// 本地端口；0 表示由系统自动分配
    #[serde(default)]
    local_port: u16,
    /// UDP：把数据发回最近一次收到包的来源，而不是配置里的对端
    #[serde(default)]
    reply_to_source: bool,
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
fn local_bind_addr(remote: &SocketAddr, host: &str, port: u16) -> Result<SocketAddr, String> {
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

fn open_net_core(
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
fn open_net(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    cfg: NetConfig,
) -> Result<ConnInfo, String> {
    let session = session_of(&state, &id);
    open_net_core(&session, notifier_for(&app, &id), cfg)
}

#[tauri::command]
fn close_conn(state: State<AppState>, id: String) {
    let session = session_of(&state, &id);
    close_session(&session);
}

/// 关闭选项卡：断开连接并彻底释放该会话。
#[tauri::command]
fn drop_session(state: State<AppState>, id: String) {
    if let Some(session) = state.sessions.lock_ok().remove(&id) {
        close_session(&session);
    }
    // 关掉该会话的落盘句柄；auto 文件保留在磁盘上，重新打开会重建
    state.logs.lock_ok().remove(&id);
}

#[tauri::command]
fn get_status(state: State<AppState>, id: String) -> Option<ConnInfo> {
    session_of(&state, &id).lock_ok().info.clone()
}

/// 写出并等待结果；写不进去（对端不收）时最多等 SEND_TIMEOUT，避免界面无限期挂起。
fn send_core(session: &SharedSession, data: Vec<u8>) -> Result<usize, String> {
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
async fn send_data(
    state: State<'_, AppState>,
    id: String,
    data: Vec<u8>,
) -> Result<usize, String> {
    let session = session_of(&state, &id);
    tauri::async_runtime::spawn_blocking(move || send_core(&session, data))
        .await
        .map_err(|e| e.to_string())?
}

// ---------------------------------------------------------------- 编码

/// 发送端编码。encoding_rs 的 `encode()` 会把无法映射的字符写成 HTML 数字字符引用
/// （如 `&#20013;`），直接发出去等于把实体串当数据发走，所以这里逐字符回退成 `?`。
fn encode_text_bytes(enc: &str, text: &str) -> Vec<u8> {
    if enc == "ascii" {
        // ASCII 模式按 7-bit 处理，与接收侧“非 ASCII 显示为 ·”的口径一致
        return text
            .chars()
            .map(|c| if (c as u32) < 0x80 { c as u8 } else { b'?' })
            .collect();
    }
    let codec = match enc {
        "gbk" => encoding_rs::GBK,
        "big5" => encoding_rs::BIG5,
        "shift_jis" => encoding_rs::SHIFT_JIS,
        "utf-16le" => encoding_rs::UTF_16LE,
        _ => encoding_rs::UTF_8,
    };
    let (bytes, _, had_errors) = codec.encode(text);
    if !had_errors {
        return bytes.into_owned();
    }
    let mut out = Vec::with_capacity(text.len());
    let mut tmp = [0u8; 4];
    for ch in text.chars() {
        let s = ch.encode_utf8(&mut tmp);
        let (b, _, err) = codec.encode(s);
        if err {
            out.push(b'?');
        } else {
            out.extend_from_slice(&b);
        }
    }
    out
}

// ---------------------------------------------------------------- 配置

#[tauri::command]
fn get_config(state: State<AppState>) -> AppConfig {
    state.config.lock_ok().clone()
}

#[tauri::command]
fn save_config(state: State<AppState>, config: AppConfig) -> Result<(), String> {
    let path = state.config_path.lock_ok().clone();
    let path = path.ok_or("配置路径未初始化")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    /* 原子替换：先写同目录的临时文件，再 rename 覆盖。
       直接 write 若中途崩溃/断电会留下半截 JSON，导致下次启动配置全部读不出。 */
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, json).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(e.to_string());
    }
    *state.config.lock_ok() = config;
    Ok(())
}

#[tauri::command]
fn save_log(path: String, content: String) -> Result<(), String> {
    std::fs::write(&path, content).map_err(|e| format!("写入 {} 失败: {}", path, e))
}

/// 上次导出所选目录：下次导出的重名检查以此为基准（没有则用文档目录）。
static LAST_SAVE_DIR: Mutex<Option<PathBuf>> = Mutex::new(None);

fn documents_dir() -> PathBuf {
    let base = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&base).join("Documents")
}

/// 默认文件名在目标目录已存在时自动追加序号（-2、-3…），
/// 避免时间戳相同的连续导出每次都弹「是否覆盖」。
fn bump_duplicate_name(dir: &PathBuf, default_name: &str) -> String {
    if !dir.join(default_name).exists() {
        return default_name.to_string();
    }
    let stem = std::path::Path::new(default_name)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| default_name.to_string());
    let ext = std::path::Path::new(default_name)
        .extension()
        .map(|s| s.to_string_lossy().into_owned());
    for n in 2..50 {
        let candidate = match &ext {
            Some(e) => format!("{stem}-{n}.{e}"),
            None => format!("{stem}-{n}"),
        };
        if !dir.join(&candidate).exists() {
            return candidate;
        }
    }
    default_name.to_string()
}

// ---------------------------------------------------------------- 日志落盘

/// 应用数据根目录：Windows 下固定用 %APPDATA%\SerialTools，
/// 避免 Tauri 按 bundle identifier 生成 org.soraworld.serialtools 目录。
fn app_data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    #[cfg(windows)]
    {
        if let Ok(base) = std::env::var("APPDATA") {
            return Ok(PathBuf::from(base).join("SerialTools"));
        }
    }
    app.path().app_config_dir().map_err(|e| e.to_string())
}

/// 读取设置里的目录；留空时用 fallback（应用数据目录 logs）。
fn configured_dir(state: &AppState, key: &str, fallback: PathBuf) -> PathBuf {
    let value = state
        .config
        .lock()
        .unwrap()
        .settings
        .get(key)
        .and_then(|v| v.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    if value.is_empty() { fallback } else { PathBuf::from(value) }
}

/// 每会话自动记录日志的目录，可由设置里的 logDir 覆盖。
/// 每次连接新建 auto-{日期时间}-{id}.log，不再截断历史。
fn logs_dir(app: &AppHandle, state: &AppState) -> Result<PathBuf, String> {
    let fallback = app_data_dir(app)?.join("logs");
    let dir = configured_dir(state, "logDir", fallback);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// 录制文件目录，可由设置里的 recordDir 覆盖；默认与 logs 平级的 records。
fn record_dir(app: &AppHandle, state: &AppState) -> Result<PathBuf, String> {
    let fallback = app_data_dir(app)?.join("records");
    let dir = configured_dir(state, "recordDir", fallback);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// 打开串口/网络时调用：按日期时间新建该会话的自动记录文件。返回文件路径。
#[tauri::command]
fn log_reset(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    stamp: String,
) -> Result<String, String> {
    let dir = logs_dir(&app, &state)?;
    let safe_stamp = stamp.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|', ' '], "-");
    let path = dir.join(format!("auto-{safe_stamp}-{id}.log"));
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let log = log_of(state.inner(), &id);
    let mut entry = log.lock_ok();
    entry.auto = Some(file);
    entry.auto_path = Some(path.clone());
    Ok(path.to_string_lossy().into_owned())
}

/// 追加一段日志文本（已含时间戳前缀与换行）到 auto 与录制文件。
#[tauri::command]
fn log_append(state: State<AppState>, id: String, text: String) -> Result<(), String> {
    let log = log_of(state.inner(), &id);
    let mut entry = log.lock_ok();
    use std::io::Write;
    if let Some(f) = entry.auto.as_mut() {
        f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    if let Some(f) = entry.record.as_mut() {
        f.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// 开始录制：新建一个独立文件，后续追加的内容同时写进去。返回文件路径。
#[tauri::command]
fn log_record_start(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    stamp: String,
    path: Option<String>,
) -> Result<String, String> {
    let path = match path.filter(|p| !p.trim().is_empty()) {
        Some(p) => {
            let path = PathBuf::from(p);
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            path
        }
        None => {
            let dir = record_dir(&app, &state)?;
            let safe_stamp = stamp.replace(['\\', '/', ':', '*', '?', '"', '<', '>', '|', ' '], "-");
            dir.join(format!("record-{safe_stamp}-{id}.log"))
        }
    };
    let file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| e.to_string())?;
    let log = log_of(state.inner(), &id);
    let mut entry = log.lock_ok();
    entry.record = Some(file);
    entry.record_path = Some(path.clone());
    Ok(path.to_string_lossy().into_owned())
}

/// 停止录制：关闭文件，返回录制文件路径。
#[tauri::command]
fn log_record_stop(state: State<AppState>, id: String) -> Result<Option<String>, String> {
    let log = log_of(state.inner(), &id);
    let mut entry = log.lock_ok();
    let _ = entry.record.take();
    Ok(entry
        .record_path
        .take()
        .map(|p| p.to_string_lossy().into_owned()))
}

/// 导出 = 把该会话的自动记录文件复制到目标路径（连接期间持续写入，复制的是当前完整内容）。
#[tauri::command]
fn log_export_copy(state: State<AppState>, id: String, dest: String) -> Result<u64, String> {
    let src = existing_log(state.inner(), &id)
        .and_then(|log| log.lock_ok().auto_path.clone())
        .ok_or("该会话还没有打开过连接，暂无记录可导出")?;
    std::fs::copy(&src, &dest).map_err(|e| format!("复制失败：{e}"))
}

/// 用系统文件关联打开会话的自动记录日志（相当于资源管理器里双击它）。
#[tauri::command]
fn log_reveal(state: State<AppState>, id: String) -> Result<(), String> {
    let path = existing_log(state.inner(), &id)
        .and_then(|log| log.lock_ok().auto_path.clone())
        .ok_or("该会话还没有打开过连接，暂无记录")?;
    if !path.exists() {
        return Err("记录文件不存在".into());
    }
    #[cfg(windows)]
    webview2::shell_open(&path.to_string_lossy(), true);
    #[cfg(not(windows))]
    let _ = path;
    Ok(())
}

/// 弹出“另存为”对话框（系统自带覆盖确认）。用户取消时返回 None。
#[tauri::command]
async fn pick_save_path(app: AppHandle, default_name: String) -> Result<Option<String>, String> {
    let start_dir = LAST_SAVE_DIR.lock_ok().clone().unwrap_or_else(documents_dir);
    let default_name = bump_duplicate_name(&start_dir, &default_name);
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter("日志文件", &["log"])
            .add_filter("文本文件", &["txt"])
            .add_filter("所有文件", &["*"])
            .set_file_name(default_name)
            .blocking_save_file()
    })
    .await
    .map_err(|e| e.to_string())?;

    match picked {
        Some(p) => {
            let path = p.into_path().map_err(|e| e.to_string())?;
            if let Some(parent) = path.parent() {
                *LAST_SAVE_DIR.lock_ok() = Some(parent.to_path_buf());
            }
            Ok(Some(path.to_string_lossy().into_owned()))
        }
        None => Ok(None),
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct DefaultDirs {
    log_dir: String,
    record_dir: String,
}

/// 设置页展示用：计算默认日志/录制目录的真实路径。
#[tauri::command]
fn default_dirs(app: AppHandle) -> Result<DefaultDirs, String> {
    let base = app_data_dir(&app)?;
    Ok(DefaultDirs {
        log_dir: base.join("logs").to_string_lossy().into_owned(),
        record_dir: base.join("records").to_string_lossy().into_owned(),
    })
}

/// 用资源管理器打开目录；目录不存在时先创建。
#[tauri::command]
fn open_folder(path: String) -> Result<(), String> {
    if path.trim().is_empty() {
        return Err("目录为空".into());
    }
    let dir = PathBuf::from(path);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    webview2::shell_open(&dir.to_string_lossy(), true);
    #[cfg(not(windows))]
    let _ = &dir;
    Ok(())
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct HistoryFile {
    name: String,
    path: String,
    size: u64,
    modified: u64,
    kind: String,
}

fn list_history_dir(dir: &PathBuf, kind: &str) -> Vec<HistoryFile> {
    let mut out = Vec::new();
    let Ok(entries) = std::fs::read_dir(dir) else { return out };
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
        if ext != "log" && ext != "txt" {
            continue;
        }
        let meta = entry.metadata().ok();
        out.push(HistoryFile {
            name: path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
            path: path.to_string_lossy().into_owned(),
            size: meta.as_ref().map(|m| m.len()).unwrap_or(0),
            modified: meta
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_millis() as u64)
                .unwrap_or(0),
            kind: kind.to_string(),
        });
    }
    out
}

/// 列出历史日志与录制文件，按修改时间倒序。
#[tauri::command]
fn history_list(app: AppHandle, state: State<AppState>) -> Result<Vec<HistoryFile>, String> {
    let logs = logs_dir(&app, &state)?;
    let records = record_dir(&app, &state)?;
    let mut items = list_history_dir(&logs, "log");
    items.extend(list_history_dir(&records, "record"));
    items.sort_by(|a, b| b.modified.cmp(&a.modified));
    Ok(items)
}

/// 校验目标文件确实位于历史日志/录制目录内，避免任意路径删除。
fn ensure_history_file(app: &AppHandle, state: &AppState, path: &str) -> Result<PathBuf, String> {
    let target = std::fs::canonicalize(path).map_err(|e| e.to_string())?;
    if !target.is_file() {
        return Err("目标不是文件".into());
    }
    let logs = std::fs::canonicalize(logs_dir(app, state)?).map_err(|e| e.to_string())?;
    let records = std::fs::canonicalize(record_dir(app, state)?).map_err(|e| e.to_string())?;
    if target.starts_with(&logs) || target.starts_with(&records) {
        Ok(target)
    } else {
        Err("路径不在历史日志目录内".into())
    }
}

#[tauri::command]
fn history_delete(app: AppHandle, state: State<AppState>, path: String) -> Result<(), String> {
    let target = ensure_history_file(&app, &state, &path)?;
    std::fs::remove_file(target).map_err(|e| e.to_string())
}

#[tauri::command]
fn history_open(app: AppHandle, state: State<AppState>, path: String) -> Result<(), String> {
    let target = ensure_history_file(&app, &state, &path)?;
    #[cfg(windows)]
    webview2::shell_open(&target.to_string_lossy(), true);
    #[cfg(not(windows))]
    let _ = &target;
    Ok(())
}

/// 清空历史日志与录制文件；正在写入的文件会跳过。
#[tauri::command]
fn history_clear(app: AppHandle, state: State<AppState>) -> Result<usize, String> {
    let dirs = [logs_dir(&app, &state)?, record_dir(&app, &state)?];
    let mut removed = 0usize;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_file() && std::fs::remove_file(path).is_ok() {
                removed += 1;
            }
        }
    }
    Ok(removed)
}

/// 选择目录（用于日志/录制路径设置），取消返回 None。
#[tauri::command]
async fn pick_dir(app: AppHandle) -> Result<Option<String>, String> {
    let picked = tauri::async_runtime::spawn_blocking(move || app.dialog().file().blocking_pick_folder())
        .await
        .map_err(|e| e.to_string())?;
    match picked {
        Some(p) => {
            let path = p.into_path().map_err(|e| e.to_string())?;
            Ok(Some(path.to_string_lossy().into_owned()))
        }
        None => Ok(None),
    }
}

#[tauri::command]
fn encode_text(text: String, enc: String) -> Vec<u8> {
    encode_text_bytes(&enc, &text)
}

#[tauri::command]
fn default_log_path() -> String {
    let base = std::env::var("USERPROFILE").unwrap_or_else(|_| ".".into());
    std::path::Path::new(&base)
        .join("Documents")
        .join("serial-log.txt")
        .to_string_lossy()
        .into_owned()
}

// ---------------------------------------------------------------- 窗口（无边框自绘标题栏）

fn main_window(app: &AppHandle) -> Option<tauri::WebviewWindow> {
    app.get_webview_window("main")
}

/// 窗口比屏幕还大时先收缩，再居中。
/// 配置里的 `center: true` 只保证位置居中，尺寸超出屏幕时上下会被裁掉。
fn fit_and_center(w: &tauri::WebviewWindow) {
    let monitor = w
        .current_monitor()
        .ok()
        .flatten()
        .or_else(|| w.primary_monitor().ok().flatten());
    let Some(mon) = monitor else { return };
    let screen = mon.size();
    let scale = mon.scale_factor();
    let Ok(mut size) = w.outer_size() else { return };

    /* 留出任务栏和一圈边距，但不低于窗口最小尺寸 */
    let max_w = screen.width.saturating_sub((80.0 * scale) as u32).max(900);
    let max_h = screen.height.saturating_sub((120.0 * scale) as u32).max(600);
    if size.width > max_w || size.height > max_h {
        size = tauri::PhysicalSize::new(size.width.min(max_w), size.height.min(max_h));
        let _ = w.set_size(size);
    }

    let origin = mon.position();
    let x = origin.x + (screen.width.saturating_sub(size.width) / 2) as i32;
    let y = origin.y + (screen.height.saturating_sub(size.height) / 2) as i32;
    let _ = w.set_position(tauri::PhysicalPosition::new(x, y));
}

/// 正在连接/监听中的会话数（info 在打开后置位、close 后清空）。
fn open_session_count(app: &AppHandle) -> usize {
    let state = app.state::<AppState>();
    let count = state
        .sessions
        .lock()
        .unwrap()
        .values()
        .filter(|s| s.lock_ok().info.is_some())
        .count();
    count
}

#[tauri::command]
fn force_exit(app: AppHandle) {
    app.exit(0);
}

#[tauri::command]
fn win_minimize(app: AppHandle) {
    if let Some(w) = main_window(&app) {
        let _ = w.minimize();
    }
}

#[tauri::command]
fn win_toggle_maximize(app: AppHandle) -> bool {
    let Some(w) = main_window(&app) else {
        return false;
    };
    let maximized = w.is_maximized().unwrap_or(false);
    let _ = if maximized { w.unmaximize() } else { w.maximize() };
    !maximized
}

#[tauri::command]
fn win_close(app: AppHandle) {
    if let Some(w) = main_window(&app) {
        let _ = w.close();
    }
}

// ---------------------------------------------------------------- WebView2 运行时

/// Windows 上没有 WebView2 运行时的话，Tauri 连窗口都创建不出来，而 release 版
/// 没有控制台，进程会静默退出。这里在启动前先检测，缺了就弹系统对话框引导安装。
///
/// 只用了三个 Win32 导出函数，不引入 windows crate（它会给 release 编译增加不少时间）。
#[cfg(windows)]
mod webview2 {
    use std::ffi::c_void;

    type Handle = *mut c_void;

    const MB_YESNO: u32 = 0x0000_0004;
    const MB_ICONWARNING: u32 = 0x0000_0030;
    const MB_SETFOREGROUND: u32 = 0x0001_0000;
    const IDYES: i32 = 6;
    const SW_SHOWNORMAL: i32 = 1;

    #[link(name = "user32")]
    extern "system" {
        fn MessageBoxW(hwnd: Handle, text: *const u16, caption: *const u16, utype: u32) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetUserDefaultLocaleName(buffer: *mut u16, len: i32) -> i32;
    }

    #[link(name = "shell32")]
    extern "system" {
        fn ShellExecuteW(
            hwnd: Handle,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> Handle;
    }

    /// 微软官方下载页实测可用的语言区域，其余区域回退英文。
    const LOCALES: &[&str] = &[
        "ar-sa", "bg-bg", "cs-cz", "da-dk", "de-de", "el-gr", "en-us", "es-es", "et-ee", "fi-fi",
        "fr-fr", "he-il", "hi-in", "hr-hr", "hu-hu", "id-id", "it-it", "ja-jp", "ko-kr", "lt-lt",
        "lv-lv", "ms-my", "nb-no", "nl-nl", "pl-pl", "pt-br", "pt-pt", "ro-ro", "ru-ru", "sk-sk",
        "sl-si", "sr-latn-rs", "sv-se", "th-th", "tr-tr", "uk-ua", "vi-vn", "zh-cn", "zh-tw",
    ];

    const TITLE_MISSING: &str = "SerialTools · 缺少 WebView2 运行时";
    const TEXT_MISSING: &str = "SerialTools 需要 Microsoft Edge WebView2 运行时才能启动，但当前系统未检测到它。\n\n\
是否打开微软官方下载页面？下载并安装 WebView2 运行时后，重新启动本程序即可正常使用。";

    fn wide(text: &str) -> Vec<u16> {
        text.encode_utf16().chain(std::iter::once(0)).collect()
    }

    /// 系统区域设置（用户默认区域），例如 `zh-CN`。
    fn system_locale() -> String {
        let mut buffer = [0u16; 85];
        let len = unsafe { GetUserDefaultLocaleName(buffer.as_mut_ptr(), buffer.len() as i32) };
        if len > 1 {
            String::from_utf16_lossy(&buffer[..len as usize - 1])
        } else {
            String::new()
        }
    }

    /// 把区域设置映射成官方下载页里对应的语言路径。
    pub fn url_for_locale(locale: &str) -> String {
        let locale = locale.to_lowercase().replace('_', "-");
        let resolved = if LOCALES.contains(&locale.as_str()) {
            locale
        } else {
            // 形如 zh-Hans-CN：去掉脚本子标签再匹配一次。
            let parts: Vec<&str> = locale.split('-').collect();
            let without_script = if parts.len() == 3 {
                format!("{}-{}", parts[0], parts[2])
            } else {
                String::new()
            };
            if LOCALES.contains(&without_script.as_str()) {
                without_script
            } else {
                "en-us".to_string()
            }
        };
        format!("https://developer.microsoft.com/{resolved}/microsoft-edge/webview2/#download-section")
    }

    fn download_url() -> String {
        url_for_locale(&system_locale())
    }

    /// 弹「是 / 否」对话框，返回是否点了「是」。
    fn prompt(message: &str) -> bool {
        let text = wide(message);
        let caption = wide(TITLE_MISSING);
        let choice = unsafe {
            MessageBoxW(
                std::ptr::null_mut(),
                text.as_ptr(),
                caption.as_ptr(),
                MB_YESNO | MB_ICONWARNING | MB_SETFOREGROUND,
            )
        };
        choice == IDYES
    }

    /// 用系统关联程序打开文件 / URL；没有关联时退回记事本（仅对文件有意义）。
    pub fn shell_open(target: &str, fallback_notepad: bool) {
        let verb = wide("open");
        let file = wide(target);
        let h = unsafe {
            ShellExecuteW(
                std::ptr::null_mut(),
                verb.as_ptr(),
                file.as_ptr(),
                std::ptr::null(),
                std::ptr::null(),
                SW_SHOWNORMAL,
            )
        };
        // ShellExecuteW 返回值 > 32 才算成功；没有关联程序时退回 notepad
        if (h as isize) <= 32 && fallback_notepad {
            let exe = wide("notepad.exe");
            let param = wide(target);
            unsafe {
                let _ = ShellExecuteW(
                    std::ptr::null_mut(),
                    verb.as_ptr(),
                    exe.as_ptr(),
                    param.as_ptr(),
                    std::ptr::null(),
                    SW_SHOWNORMAL,
                );
            }
        }
    }

    fn open_download_page() {
        shell_open(&download_url(), false);
    }

    /// 启动前确认运行时可用；缺失时提示并引导下载，返回 false 让调用方退出。
    pub fn ensure_runtime() -> bool {
        if tauri::webview_version().is_ok() {
            return true;
        }
        if prompt(TEXT_MISSING) {
            open_download_page();
        }
        false
    }

    /// 运行时在但窗口仍创建失败时，把错误原文和下载页一起给出来。
    pub fn report_startup_failure(detail: &str) {
        let message = format!(
            "SerialTools 启动失败：\n\n{detail}\n\n\
如果问题与 WebView2 运行时有关，可安装后重试。下载页：\n{url}\n\n是否打开该页面？",
            url = download_url()
        );
        if prompt(&message) {
            open_download_page();
        }
    }
}

// ---------------------------------------------------------------- main

fn main() {
    #[cfg(windows)]
    if !webview2::ensure_runtime() {
        std::process::exit(1);
    }

    let result = tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .on_window_event(|window, event| {
            // 标题栏 ✕、Alt+F4、任务栏关闭都会走到 CloseRequested；
            // 有接口还在连接/监听时拦下，交给前端弹确认框。
            if let tauri::WindowEvent::CloseRequested { api, .. } = event {
                let open = open_session_count(window.app_handle());
                if open > 0 {
                    api.prevent_close();
                    let _ = window.emit("close-confirm", open);
                }
            }
        })
        .manage(AppState {
            sessions: Mutex::new(HashMap::new()),
            config: Mutex::new(AppConfig::default()),
            config_path: Mutex::new(None),
            logs: Mutex::new(HashMap::new()),
        })
        .setup(|app| {
            let dir = app_data_dir(app.handle())?;
            std::fs::create_dir_all(&dir)?;
            let path = dir.join("serialtools.json");
            /* 旧版本配置在 %APPDATA%\com.serialtools.app，首次启动时迁移一次 */
            if !path.exists() {
                #[cfg(windows)]
                if let Ok(base) = std::env::var("APPDATA") {
                    let old = PathBuf::from(base)
                        .join("com.serialtools.app")
                        .join("serialtools.json");
                    if old.exists() {
                        let _ = std::fs::copy(&old, &path);
                    }
                }
            }
            let cfg = std::fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str::<AppConfig>(&s).ok())
                .unwrap_or_default();
            let state = app.state::<AppState>();
            *state.config.lock_ok() = cfg;
            *state.config_path.lock_ok() = Some(path);

            if let Some(w) = app.get_webview_window("main") {
                fit_and_center(&w);
            }
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            list_ports,
            open_serial,
            open_net,
            close_conn,
            drop_session,
            get_status,
            send_data,
            get_config,
            save_config,
            save_log,
            pick_save_path,
            pick_dir,
            default_dirs,
            open_folder,
            history_list,
            history_delete,
            history_open,
            history_clear,
            encode_text,
            default_log_path,
            log_reset,
            log_append,
            log_record_start,
            log_record_stop,
            log_export_copy,
            log_reveal,
            win_minimize,
            win_toggle_maximize,
            win_close,
            force_exit
        ])
        .run(tauri::generate_context!());

    if let Err(error) = result {
        #[cfg(windows)]
        webview2::report_startup_failure(&error.to_string());
        #[cfg(not(windows))]
        eprintln!("启动 Tauri 应用失败：{error}");
        std::process::exit(1);
    }
}

// ---------------------------------------------------------------- 环回自测

#[cfg(test)]
mod tests {
    use super::*;

    fn test_notifier() -> (Notifier, mpsc::Receiver<Notice>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let n: Notifier = Arc::new(move |notice| {
            let _ = tx.lock_ok().send(notice);
        });
        (n, rx)
    }

    fn new_session() -> SharedSession {
        Arc::new(Mutex::new(Session::default()))
    }

    fn net_cfg(mode: &str, host: &str, port: u16) -> NetConfig {
        NetConfig {
            mode: mode.into(),
            host: host.into(),
            port,
            local_host: String::new(),
            local_port: 0,
            reply_to_source: false,
        }
    }

    fn local_port(info: &ConnInfo) -> u16 {
        info.local
            .as_ref()
            .expect("缺少本地地址")
            .rsplit(':')
            .next()
            .unwrap()
            .parse()
            .unwrap()
    }

    fn recv_notice(rx: &mpsc::Receiver<Notice>, what: &str) -> Notice {
        rx.recv_timeout(Duration::from_secs(3))
            .unwrap_or_else(|e| panic!("等待 {} 超时: {}", what, e))
    }

    #[test]
    fn tcp_server_accepts_multiple_clients() {
        let session = new_session();
        let (notifier, rx) = test_notifier();

        let info = open_net_core(&session, notifier, net_cfg("tcp-server", "127.0.0.1", 0)).unwrap();
        assert!(info.waiting, "服务端初始应处于监听中");
        let port = local_port(&info);

        // 第一个客户端
        let c1 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        match recv_notice(&rx, "第一个客户端接入") {
            Notice::Opened(i) => assert_eq!(i.kind, "tcp-server"),
            _ => panic!("期望 Opened"),
        }

        // 第二个客户端：监听线程必须仍然活着（回归 H1）
        let c2 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        match recv_notice(&rx, "第二个客户端接入") {
            Notice::Opened(_) => {}
            _ => panic!("期望 Opened"),
        }

        // 第三个客户端：确认监听仍在
        let mut c3 = TcpStream::connect(("127.0.0.1", port)).unwrap();
        match recv_notice(&rx, "第三个客户端接入") {
            Notice::Opened(_) => {}
            _ => panic!("期望 Opened"),
        }

        // 数据应从最新客户端到达
        c3.write_all(b"hi").unwrap();
        match recv_notice(&rx, "接收数据") {
            Notice::Rx(e) => assert_eq!(e.data, b"hi"),
            _ => panic!("期望 Rx"),
        }

        // 旧客户端的读取线程应已被停止
        drop(c1);
        drop(c2);

        // 关闭会话后监听停止，新连接不再被接受
        close_session(&session);
        std::thread::sleep(Duration::from_millis(200));
        assert!(
            TcpStream::connect(("127.0.0.1", port)).is_err(),
            "关闭后端口应不再监听"
        );
    }

    #[test]
    fn tcp_server_returns_to_waiting_after_client_leaves() {
        let session = new_session();
        let (notifier, rx) = test_notifier();

        let info = open_net_core(&session, notifier, net_cfg("tcp-server", "127.0.0.1", 0)).unwrap();
        let port = local_port(&info);

        let client = TcpStream::connect(("127.0.0.1", port)).unwrap();
        assert!(matches!(recv_notice(&rx, "客户端接入"), Notice::Opened(_)));

        drop(client);
        match recv_notice(&rx, "退回监听中") {
            Notice::Waiting(i) => assert!(i.waiting),
            _ => panic!("期望 Waiting"),
        }

        // 回到监听中后仍可再次接入
        let _again = TcpStream::connect(("127.0.0.1", port)).unwrap();
        assert!(matches!(recv_notice(&rx, "再次接入"), Notice::Opened(_)));

        close_session(&session);
    }

    #[test]
    fn tcp_client_roundtrip() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let session = new_session();
        let (notifier, rx) = test_notifier();
        let info = open_net_core(&session, notifier, net_cfg("tcp-client", "127.0.0.1", port))
            .unwrap();
        assert!(!info.waiting);
        assert_eq!(info.kind, "tcp-client");

        let (mut server_side, _) = listener.accept().unwrap();
        server_side
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();

        server_side.write_all(b"ping").unwrap();
        match recv_notice(&rx, "接收数据") {
            Notice::Rx(e) => assert_eq!(e.data, b"ping"),
            _ => panic!("期望 Rx"),
        }

        assert_eq!(send_core(&session, b"pong".to_vec()).unwrap(), 4);
        let mut buf = [0u8; 4];
        server_side.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"pong");

        close_session(&session);
    }

    #[test]
    fn tcp_client_passive_close_clears_session_info() {
        // 回归：对端关闭导致 tcp-client 被动断开时，后端必须同步清空 info。
        // 否则前端已显示「已关闭」，而退出检查 open_session_count 仍按 info.is_some()
        // 把它算作未关闭接口，弹出错误的退出确认。
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();

        let session = new_session();
        let (notifier, rx) = test_notifier();
        open_net_core(&session, notifier, net_cfg("tcp-client", "127.0.0.1", port)).unwrap();
        let (server_side, _) = listener.accept().unwrap();

        assert!(
            session.lock_ok().info.is_some(),
            "连接建立后 info 应置位"
        );

        drop(server_side); // 对端主动关闭
        match recv_notice(&rx, "被动断开") {
            Notice::Closed(_) => {}
            _ => panic!("期望 Closed"),
        }

        // 收到 Closed 时 auto_close_hook 已先清理 info
        assert!(
            session.lock_ok().info.is_none(),
            "被动断开后 info 应清空，否则退出检查会误判"
        );
    }

    #[test]
    fn udp_loopback_and_reply_to_source() {
        let peer = UdpSocket::bind("127.0.0.1:0").unwrap();
        peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        let peer_port = peer.local_addr().unwrap().port();

        let session = new_session();
        let (notifier, rx) = test_notifier();
        let info = open_net_core(&session, notifier, net_cfg("udp", "127.0.0.1", peer_port))
            .unwrap();
        // 端口填 0 时必须回显真实端口（回归 M7）
        assert_ne!(local_port(&info), 0);
        let local = ("127.0.0.1", local_port(&info));

        peer.send_to(b"udp-in", local).unwrap();
        match recv_notice(&rx, "UDP 接收") {
            Notice::Rx(e) => assert_eq!(e.data, b"udp-in"),
            _ => panic!("期望 Rx"),
        }

        // 默认发往配置的对端
        assert_eq!(send_core(&session, b"udp-out".to_vec()).unwrap(), 7);
        let mut buf = [0u8; 16];
        let (n, _) = peer.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"udp-out");

        close_session(&session);

        // replyToSource：数据回到最近一次发包的来源，而不是配置的对端
        let other = UdpSocket::bind("127.0.0.1:0").unwrap();
        other
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let session2 = new_session();
        let (notifier2, rx2) = test_notifier();
        let mut cfg = net_cfg("udp", "127.0.0.1", peer_port);
        cfg.reply_to_source = true;
        let info2 = open_net_core(&session2, notifier2, cfg).unwrap();
        let local2 = ("127.0.0.1", local_port(&info2));

        other.send_to(b"from-other", local2).unwrap();
        match recv_notice(&rx2, "UDP 接收") {
            Notice::Rx(e) => assert_eq!(e.data, b"from-other"),
            _ => panic!("期望 Rx"),
        }
        assert_eq!(send_core(&session2, b"reply".to_vec()).unwrap(), 5);
        let (n, _) = other.recv_from(&mut buf).unwrap();
        assert_eq!(&buf[..n], b"reply");

        close_session(&session2);
    }

    /// Windows 的 COM 句柄不支持 FlushFileBuffers（ERROR_INVALID_FUNCTION = 1）。
    /// 回归：写入成功、仅 flush 失败时，发送必须算成功。
    struct FlushBroken {
        written: Vec<u8>,
    }

    impl Write for FlushBroken {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.written.extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Err(std::io::Error::from_raw_os_error(1))
        }
    }

    #[test]
    fn flush_failure_is_not_a_send_failure() {
        let session = new_session();
        let store = Arc::new(Mutex::new(FlushBroken { written: Vec::new() }));
        {
            let mut s = session.lock_ok();
            s.writer = Some(Arc::new(Mutex::new(
                Box::new(StoreProbe(store.clone())) as Box<dyn Write + Send>
            )));
            s.info = Some(ConnInfo {
                kind: "serial".into(),
                label: "test".into(),
                waiting: false,
                local: None,
            });
        }

        assert_eq!(send_core(&session, b"AT\r\n".to_vec()).unwrap(), 4);
        assert_eq!(
            store.lock_ok().written.as_slice(),
            b"AT\r\n".as_slice()
        );
    }

    /// 把写入落到外部缓冲区，便于断言实际发出的字节
    struct StoreProbe(Arc<Mutex<FlushBroken>>);

    impl Write for StoreProbe {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0.lock_ok().write(buf)
        }
        fn flush(&mut self) -> std::io::Result<()> {
            self.0.lock_ok().flush()
        }
    }

    #[test]
    fn tcp_client_binds_requested_local_port() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        // 先占一个端口再释放，确保它当前空闲
        let probe = TcpListener::bind("127.0.0.1:0").unwrap();
        let local_port = probe.local_addr().unwrap().port();
        drop(probe);

        let session = new_session();
        let (notifier, _rx) = test_notifier();
        let mut cfg = net_cfg("tcp-client", "127.0.0.1", port);
        cfg.local_host = "127.0.0.1".into();
        cfg.local_port = local_port;
        let info = open_net_core(&session, notifier, cfg).unwrap();

        assert!(
            info.local.as_deref().unwrap_or("").ends_with(&format!(":{}", local_port)),
            "本地端口应为 {}，实际 {:?}",
            local_port,
            info.local
        );
        // 对端确实看到了来自该端口的连接
        let (_, peer) = listener.accept().unwrap();
        assert_eq!(peer.port(), local_port);

        close_session(&session);
    }

    #[test]
    fn local_bind_addr_defaults_by_family() {
        let v4: SocketAddr = "1.2.3.4:80".parse().unwrap();
        let v6: SocketAddr = "[::1]:80".parse().unwrap();
        assert_eq!(
            local_bind_addr(&v4, "", 0).unwrap(),
            "0.0.0.0:0".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            local_bind_addr(&v6, "", 0).unwrap(),
            "[::]:0".parse::<SocketAddr>().unwrap()
        );
        assert_eq!(
            local_bind_addr(&v4, "127.0.0.1", 5000).unwrap(),
            "127.0.0.1:5000".parse::<SocketAddr>().unwrap()
        );
        // 地址族不一致必须报错，而不是悄悄连上
        assert!(local_bind_addr(&v4, "::1", 0).is_err());
    }

    #[test]
    fn send_rejected_while_server_waiting() {        let session = new_session();
        let (notifier, _rx) = test_notifier();
        open_net_core(&session, notifier, net_cfg("tcp-server", "127.0.0.1", 0)).unwrap();
        let err = send_core(&session, b"x".to_vec()).unwrap_err();
        assert!(err.contains("客户端"), "实际错误: {}", err);
        close_session(&session);
    }

    #[test]
    fn sessions_are_independent() {
        // 两个会话各自连接、互不影响；关闭其中一个不影响另一个
        let l1 = TcpListener::bind("127.0.0.1:0").unwrap();
        let p1 = l1.local_addr().unwrap().port();
        let l2 = TcpListener::bind("127.0.0.1:0").unwrap();
        let p2 = l2.local_addr().unwrap().port();

        let a = new_session();
        let b = new_session();
        let (na, ra) = test_notifier();
        let (nb, rb) = test_notifier();

        open_net_core(&a, na, net_cfg("tcp-client", "127.0.0.1", p1)).unwrap();
        open_net_core(&b, nb, net_cfg("tcp-client", "127.0.0.1", p2)).unwrap();

        let (mut s1, _) = l1.accept().unwrap();
        let (mut s2, _) = l2.accept().unwrap();
        s1.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
        s2.set_read_timeout(Some(Duration::from_secs(3))).unwrap();

        s1.write_all(b"aaa").unwrap();
        s2.write_all(b"bbb").unwrap();
        match recv_notice(&ra, "会话 A 接收") {
            Notice::Rx(e) => assert_eq!(e.data, b"aaa"),
            _ => panic!("期望 Rx"),
        }
        match recv_notice(&rb, "会话 B 接收") {
            Notice::Rx(e) => assert_eq!(e.data, b"bbb"),
            _ => panic!("期望 Rx"),
        }

        // 关闭 A，B 仍可收发
        close_session(&a);
        assert_eq!(send_core(&b, b"pong".to_vec()).unwrap(), 4);
        let mut buf = [0u8; 4];
        s2.read_exact(&mut buf).unwrap();
        assert_eq!(&buf, b"pong");

        close_session(&b);
    }

    #[test]
    fn webview2_download_url_follows_locale() {
        let u = |l: &str| webview2::url_for_locale(l);
        assert!(u("zh-CN").contains("/zh-cn/microsoft-edge/webview2/"));
        assert!(u("zh_CN").contains("/zh-cn/"));          // 下划线写法
        assert!(u("zh-Hans-CN").contains("/zh-cn/"));     // 三段的脚本子标签
        assert!(u("en-US").contains("/en-us/"));
        assert!(u("xx-YY").contains("/en-us/"));          // 未知区域回退英文
        assert!(u("").ends_with("#download-section"));
    }

    #[test]
    fn encode_never_emits_numeric_character_references() {
        // 回归 H4：无法映射的字符不能变成 "&#NNNN;"
        assert_eq!(encode_text_bytes("ascii", "中A"), b"?A");
        assert_eq!(encode_text_bytes("gbk", "中"), vec![0xD6, 0xD0]);
        let gbk_emoji = encode_text_bytes("gbk", "😀");
        assert_eq!(gbk_emoji, vec![b'?']);
        let gbk_mixed = encode_text_bytes("gbk", "中😀");
        assert_eq!(gbk_mixed, vec![0xD6, 0xD0, b'?']);
        assert_eq!(encode_text_bytes("utf-8", "中"), "中".as_bytes());
    }
}
