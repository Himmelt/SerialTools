#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::io::{ErrorKind, Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream, ToSocketAddrs, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};

// ---------------------------------------------------------------- state

type Writer = Arc<Mutex<Box<dyn Write + Send>>>;

#[derive(Clone, Serialize)]
struct ConnInfo {
    kind: String,
    label: String,
}

#[derive(Default)]
struct Session {
    writer: Option<Writer>,
    stop: Option<Arc<AtomicBool>>,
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
    session: Mutex<Session>,
    config: Mutex<AppConfig>,
    config_path: Mutex<Option<PathBuf>>,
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

// ---------------------------------------------------------------- reader

fn spawn_reader(
    app: AppHandle,
    mut reader: Box<dyn Read + Send>,
    stop: Arc<AtomicBool>,
    eof_means_closed: bool,
) {
    std::thread::spawn(move || {
        let mut buf = [0u8; 8192];
        loop {
            if stop.load(Ordering::Relaxed) {
                return;
            }
            match reader.read(&mut buf) {
                Ok(0) => {
                    if eof_means_closed {
                        let _ = app.emit("conn-closed", "对端已关闭连接");
                        return;
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                Ok(n) => {
                    let _ = app.emit(
                        "rx",
                        RxEvent {
                            data: buf[..n].to_vec(),
                            ts: now_ms(),
                        },
                    );
                }
                Err(e) => match e.kind() {
                    ErrorKind::TimedOut | ErrorKind::WouldBlock | ErrorKind::Interrupted => continue,
                    _ => {
                        if !stop.load(Ordering::Relaxed) {
                            let _ = app.emit("conn-closed", e.to_string());
                        }
                        return;
                    }
                },
            }
        }
    });
}

fn close_session(state: &AppState) {
    let mut s = state.session.lock().unwrap();
    if let Some(stop) = s.stop.take() {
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

#[tauri::command]
fn open_serial(
    app: AppHandle,
    state: State<AppState>,
    cfg: SerialConfig,
) -> Result<ConnInfo, String> {
    close_session(&state);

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
        .timeout(Duration::from_millis(50))
        .open()
        .map_err(|e| format!("打开 {} 失败: {}", cfg.port, e))?;

    let reader = port.try_clone().map_err(|e| e.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    spawn_reader(app, Box::new(reader), stop.clone(), false);

    let info = ConnInfo {
        kind: "serial".into(),
        label: format!("{} @ {}", cfg.port, cfg.baud),
    };
    let mut s = state.session.lock().unwrap();
    s.writer = Some(Arc::new(Mutex::new(Box::new(port) as Box<dyn Write + Send>)));
    s.stop = Some(stop);
    s.info = Some(info.clone());
    Ok(info)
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
}

struct UdpWriter {
    sock: UdpSocket,
    peer: SocketAddr,
}

impl Write for UdpWriter {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.sock.send_to(buf, self.peer)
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

fn spawn_accept(app: AppHandle, listener: TcpListener, stop: Arc<AtomicBool>) {
    std::thread::spawn(move || loop {
        if stop.load(Ordering::Relaxed) {
            return;
        }
        match listener.accept() {
            Ok((stream, peer)) => {
                if stream.set_nonblocking(false).is_err() {
                    continue;
                }
                let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
                let reader = match stream.try_clone() {
                    Ok(r) => r,
                    Err(_) => continue,
                };

                let state = app.state::<AppState>();
                let new_stop = Arc::new(AtomicBool::new(false));
                {
                    let mut s = state.session.lock().unwrap();
                    if let Some(old) = s.stop.take() {
                        old.store(true, Ordering::Relaxed);
                    }
                    s.stop = Some(new_stop.clone());
                    s.writer = Some(Arc::new(Mutex::new(Box::new(stream) as Box<dyn Write + Send>)));
                    s.info = Some(ConnInfo {
                        kind: "tcp-server".into(),
                        label: format!("客户端 {}", peer),
                    });
                }
                spawn_reader(app.clone(), Box::new(reader), new_stop, true);
                let _ = app.emit(
                    "conn-opened",
                    ConnInfo {
                        kind: "tcp-server".into(),
                        label: format!("客户端 {}", peer),
                    },
                );
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(_) => return,
        }
    });
}

#[tauri::command]
fn open_net(app: AppHandle, state: State<AppState>, cfg: NetConfig) -> Result<ConnInfo, String> {
    close_session(&state);
    let stop = Arc::new(AtomicBool::new(false));

    let info = match cfg.mode.as_str() {
        "tcp-client" => {
            let addr = resolve(&cfg.host, cfg.port)?;
            let stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))
                .map_err(|e| format!("连接 {} 失败: {}", addr, e))?;
            let _ = stream.set_nodelay(true);
            let _ = stream.set_read_timeout(Some(Duration::from_millis(50)));
            let reader = stream.try_clone().map_err(|e| e.to_string())?;
            spawn_reader(app, Box::new(reader), stop.clone(), true);
            let mut s = state.session.lock().unwrap();
            s.writer = Some(Arc::new(Mutex::new(Box::new(stream) as Box<dyn Write + Send>)));
            ConnInfo {
                kind: "tcp-client".into(),
                label: format!("TCP {}", addr),
            }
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
            spawn_accept(app, listener, stop.clone());
            ConnInfo {
                kind: "tcp-server".into(),
                label: format!("监听 {}:{}，等待客户端", bind_host, cfg.port),
            }
        }
        "udp" => {
            let peer = resolve(&cfg.host, cfg.port)?;
            let sock = UdpSocket::bind(("0.0.0.0", cfg.local_port))
                .map_err(|e| format!("绑定本地端口 {} 失败: {}", cfg.local_port, e))?;
            sock.set_read_timeout(Some(Duration::from_millis(50)))
                .map_err(|e| e.to_string())?;
            let reader = sock.try_clone().map_err(|e| e.to_string())?;
            spawn_reader(app, Box::new(reader), stop.clone(), false);
            let mut s = state.session.lock().unwrap();
            s.writer = Some(Arc::new(Mutex::new(Box::new(UdpWriter { sock, peer }))));
            ConnInfo {
                kind: "udp".into(),
                label: format!("UDP 本地:{} -> {}", cfg.local_port, peer),
            }
        }
        other => return Err(format!("未知模式: {}", other)),
    };

    let mut s = state.session.lock().unwrap();
    s.stop = Some(stop);
    s.info = Some(info.clone());
    Ok(info)
}

#[tauri::command]
fn close_conn(state: State<AppState>) {
    close_session(&state);
}

#[tauri::command]
fn get_status(state: State<AppState>) -> Option<ConnInfo> {
    state.session.lock().unwrap().info.clone()
}

#[tauri::command]
fn send_data(state: State<AppState>, data: Vec<u8>) -> Result<usize, String> {
    let writer = state.session.lock().unwrap().writer.clone();
    let writer = writer.ok_or("尚未建立连接")?;
    let mut w = writer.lock().unwrap();
    w.write_all(&data).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())?;
    Ok(data.len())
}

// ---------------------------------------------------------------- config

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

#[tauri::command]
fn encode_text(text: String, enc: String) -> Vec<u8> {
    let codec = match enc.as_str() {
        "gbk" => encoding_rs::GBK,
        "big5" => encoding_rs::BIG5,
        "shift_jis" => encoding_rs::SHIFT_JIS,
        "utf-16le" => encoding_rs::UTF_16LE,
        "ascii" => encoding_rs::WINDOWS_1252,
        _ => encoding_rs::UTF_8,
    };
    codec.encode(&text).0.into_owned()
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

// ---------------------------------------------------------------- main

fn main() {
    tauri::Builder::default()
        .manage(AppState {
            session: Mutex::new(Session::default()),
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
            get_status,
            send_data,
            get_config,
            save_config,
            save_log,
            encode_text,
            default_log_path
        ])
        .run(tauri::generate_context!())
        .expect("启动 Tauri 应用失败");
}
