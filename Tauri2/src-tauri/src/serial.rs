//! 串口：端口枚举、USB 芯片识别、打开与接收线程装配。

use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, State};

use crate::event::notifier_for;
use crate::io::{auto_close_hook, spawn_reader};
use crate::state::{
    close_session, session_of, AppState, ConnInfo, LockExt, SharedSession, READ_TIMEOUT_MS,
};

#[derive(Serialize)]
pub(crate) struct PortItem {
    pub(crate) name: String,
    /// 可读名称，如 USB-SERIAL CH340
    pub(crate) desc: String,
    /// 悬停详情：VID/PID、厂商、序列号
    pub(crate) detail: String,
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
pub fn list_ports() -> Result<Vec<PortItem>, String> {
    let ports = serialport::available_ports().map_err(|e| e.to_string())?;
    // 设备友好名称：虚拟串口、FTDI 的 FTDIBUS 口这类 serialport 认不出的设备靠它补描述；
    // USB 口也能用它去掉尾部重复的「 (COMx)」。
    let friendly = crate::win_ports::friendly_names();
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
                    // 优先用系统的设备友好名称（Windows 一般是 USB-SERIAL CH340 这类），
                    // 其次查常见芯片对照表，最后才笼统标 USB 串口。
                    friendly
                        .get(&p.port_name)
                        .cloned()
                        .or_else(|| {
                            u.product
                                .clone()
                                .map(|s| crate::win_ports::strip_port_suffix(&s))
                        })
                        .or_else(|| usb_chip_name(u.vid, u.pid).map(str::to_string))
                        .unwrap_or_else(|| "USB 串口".into())
                }
                serialport::SerialPortType::PciPort => "PCI".into(),
                serialport::SerialPortType::BluetoothPort => "Bluetooth".into(),
                // 认不出的设备（虚拟串口、FTDI 的 FTDIBUS 口…）：
                // 用系统里的友好名称补上，取不到就留空。
                _ => friendly.get(&p.port_name).cloned().unwrap_or_default(),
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
pub(crate) struct SerialConfig {
    pub(crate) port: String,
    pub(crate) baud: u32,
    pub(crate) data_bits: u8,
    pub(crate) parity: String,
    pub(crate) stop_bits: u8,
    pub(crate) flow: String,
}

pub(crate) fn open_serial_core(
    session: &SharedSession,
    notifier: crate::event::Notifier,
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
    s.writer = Some(Arc::new(std::sync::Mutex::new(
        Box::new(port) as Box<dyn std::io::Write + Send>
    )));
    s.stop = Some(stop);
    s.info = Some(info.clone());
    Ok(info)
}

#[tauri::command]
pub fn open_serial(
    app: AppHandle,
    state: State<AppState>,
    id: String,
    cfg: SerialConfig,
) -> Result<ConnInfo, String> {
    let session = session_of(&state, &id);
    open_serial_core(&session, notifier_for(&app, &id), cfg)
}
