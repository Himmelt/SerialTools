#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::collections::HashMap;
use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_dialog::DialogExt;

// ---------------------------------------------------------------- state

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
}

fn session_of(state: &AppState, id: &str) -> SharedSession {
    let mut map = state.sessions.lock().unwrap();
    map.entry(id.to_string())
        .or_insert_with(|| Arc::new(Mutex::new(Session::default())))
        .clone()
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
) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 65535];
        loop {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            match sock.recv_from(&mut buf) {
                Ok((n, peer)) => {
                    *last_peer.lock().unwrap() = Some(peer);
                    notifier(Notice::Rx(RxEvent {
                        data: buf[..n].to_vec(),
                        ts: now_ms(),
                    }));
                }
                Err(e) => match e.kind() {
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted => continue,
                    _ => {
                        if !stop.load(Ordering::Relaxed) {
                            notifier(Notice::Closed(e.to_string()));
                        }
                        return;
                    }
                },
            }
        }
    });
}

fn close_session(session: &SharedSession) {
    let mut s = session.lock().unwrap();
    if let Some(stop) = s.stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    if let Some(stop) = s.listener_stop.take() {
        stop.store(true, Ordering::Relaxed);
    }
    s.writer = None;
    s.info = None;
}

// ---------------------------------------------------------------- serial

#[derive(Serialize)]
struct PortItem {
    name: String,
    desc: String,
}

#[tauri::command]
fn list_ports() -> Result<Vec<PortItem>, String> {
    let ports = serialport::available_ports().map_err(|e| e.to_string())?;
    Ok(ports
        .into_iter()
        .map(|p| {
            let desc = match &p.port_type {
                serialport::SerialPortType::UsbPort(u) => {
                    format!("USB VID:{:04X} PID:{:04X}", u.vid, u.pid)
                }
                serialport::SerialPortType::PciPort => "PCI".into(),
                serialport::SerialPortType::BluetoothPort => "Bluetooth".into(),
                _ => String::new(),
            };
            PortItem {
                name: p.port_name,
                desc,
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
    spawn_reader(notifier, Box::new(reader), stop.clone(), false, None);

    let info = ConnInfo {
        kind: "serial".into(),
        label: format!("{} @ {}", cfg.port, cfg.baud),
        waiting: false,
        local: None,
    };
    let mut s = session.lock().unwrap();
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
            self.last_peer.lock().unwrap().unwrap_or(self.peer)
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
                    let mut s = session.lock().unwrap();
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
                    let mut s = hook_session.lock().unwrap();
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
            Err(_) => return,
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
            let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
                .map_err(|e| format!("连接 {} 失败: {}", addr, e))?;
            let _ = stream.set_nodelay(true);
            let _ = stream.set_read_timeout(Some(Duration::from_millis(READ_TIMEOUT_MS)));
            let _ = stream.set_write_timeout(Some(SEND_TIMEOUT));
            let local = stream.local_addr().ok().map(|a| a.to_string());
            let reader = stream.try_clone().map_err(|e| e.to_string())?;
            let stop = Arc::new(AtomicBool::new(false));
            spawn_reader(notifier, Box::new(reader), stop.clone(), true, None);

            let info = ConnInfo {
                kind: "tcp-client".into(),
                label: format!("TCP {}", addr),
                waiting: false,
                local,
            };
            let mut s = session.lock().unwrap();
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
            let mut s = session.lock().unwrap();
            s.listener_stop = Some(listener_stop);
            s.info = Some(info.clone());
            Ok(info)
        }
        "udp" => {
            let peer = resolve(&cfg.host, cfg.port)?;
            let sock = UdpSocket::bind(("0.0.0.0", cfg.local_port))
                .map_err(|e| format!("绑定本地端口 {} 失败: {}", cfg.local_port, e))?;
            sock.set_read_timeout(Some(Duration::from_millis(READ_TIMEOUT_MS)))
                .map_err(|e| e.to_string())?;
            let local = sock.local_addr().ok().map(|a| a.to_string());
            let last_peer = Arc::new(Mutex::new(None));
            let reader_sock = sock.try_clone().map_err(|e| e.to_string())?;
            let stop = Arc::new(AtomicBool::new(false));
            spawn_udp_reader(
                notifier,
                reader_sock,
                stop.clone(),
                last_peer.clone(),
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
            let mut s = session.lock().unwrap();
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
    if let Some(session) = state.sessions.lock().unwrap().remove(&id) {
        close_session(&session);
    }
}

#[tauri::command]
fn get_status(state: State<AppState>, id: String) -> Option<ConnInfo> {
    session_of(&state, &id).lock().unwrap().info.clone()
}

/// 写出并等待结果；写不进去（对端不收）时最多等 SEND_TIMEOUT，避免界面无限期挂起。
fn send_core(session: &SharedSession, data: Vec<u8>) -> Result<usize, String> {
    let (writer, waiting) = {
        let s = session.lock().unwrap();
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
            Ok(mut w) => w
                .write_all(&data)
                .and_then(|_| w.flush())
                .map(|_| len),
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
    state.config.lock().unwrap().clone()
}

#[tauri::command]
fn save_config(state: State<AppState>, config: AppConfig) -> Result<(), String> {
    let path = state.config_path.lock().unwrap().clone();
    let path = path.ok_or("配置路径未初始化")?;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let json = serde_json::to_string_pretty(&config).map_err(|e| e.to_string())?;
    std::fs::write(&path, json).map_err(|e| e.to_string())?;
    *state.config.lock().unwrap() = config;
    Ok(())
}

#[tauri::command]
fn save_log(path: String, content: String) -> Result<(), String> {
    std::fs::write(&path, content).map_err(|e| format!("写入 {} 失败: {}", path, e))
}

/// 弹出“另存为”对话框（系统自带覆盖确认）。用户取消时返回 None。
#[tauri::command]
async fn pick_save_path(app: AppHandle, default_name: String) -> Result<Option<String>, String> {
    let picked = tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .add_filter("文本文件", &["txt"])
            .add_filter("所有文件", &["*"])
            .set_file_name(default_name)
            .blocking_save_file()
    })
    .await
    .map_err(|e| e.to_string())?;

    match picked {
        Some(p) => Ok(Some(
            p.into_path()
                .map_err(|e| e.to_string())?
                .to_string_lossy()
                .into_owned(),
        )),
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

// ---------------------------------------------------------------- main

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .manage(AppState {
            sessions: Mutex::new(HashMap::new()),
            config: Mutex::new(AppConfig::default()),
            config_path: Mutex::new(None),
        })
        .setup(|app| {
            let dir = app.path().app_config_dir()?;
            std::fs::create_dir_all(&dir)?;
            let path = dir.join("serialtools.json");
            let cfg = std::fs::read_to_string(&path)
                .ok()
                .and_then(|s| serde_json::from_str::<AppConfig>(&s).ok())
                .unwrap_or_default();
            let state = app.state::<AppState>();
            *state.config.lock().unwrap() = cfg;
            *state.config_path.lock().unwrap() = Some(path);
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
            encode_text,
            default_log_path,
            win_minimize,
            win_toggle_maximize,
            win_close
        ])
        .run(tauri::generate_context!())
        .expect("启动 Tauri 应用失败");
}

// ---------------------------------------------------------------- 环回自测

#[cfg(test)]
mod tests {
    use super::*;

    fn test_notifier() -> (Notifier, mpsc::Receiver<Notice>) {
        let (tx, rx) = mpsc::channel();
        let tx = Mutex::new(tx);
        let n: Notifier = Arc::new(move |notice| {
            let _ = tx.lock().unwrap().send(notice);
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

    #[test]
    fn send_rejected_while_server_waiting() {
        let session = new_session();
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
