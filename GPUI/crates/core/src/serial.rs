//! 串口：端口枚举、USB 芯片识别、打开与接收线程装配。

use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use crate::event::{ConnInfo, Notifier};
use crate::io::{auto_close_hook, spawn_reader};
use crate::registry::PortItem;
use crate::state::{close_session, LockExt, SharedSession, READ_TIMEOUT_MS};
use crate::types::SerialParams;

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

/// 枚举可用串口，识别常见 USB 转串口芯片。
pub(crate) fn list_ports() -> Result<Vec<PortItem>, String> {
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

fn parse_u32(text: &str, fallback: u32) -> u32 {
    text.trim().parse::<u32>().unwrap_or(fallback)
}

fn parse_u8(text: &str, fallback: u8) -> u8 {
    text.trim().parse::<u8>().unwrap_or(fallback)
}

/// 打开串口。`params` 里的数值字段是字符串，非法值回退到默认档位。
pub(crate) fn open_serial_core(
    session: &SharedSession,
    notifier: Notifier,
    params: &SerialParams,
) -> Result<ConnInfo, String> {
    close_session(session);

    let port_name = params.port.trim();
    if port_name.is_empty() {
        return Err("请先选择串口".into());
    }
    let baud = parse_u32(&params.baud, 115_200);
    let data_bits = match parse_u8(&params.data_bits, 8) {
        5 => serialport::DataBits::Five,
        6 => serialport::DataBits::Six,
        7 => serialport::DataBits::Seven,
        _ => serialport::DataBits::Eight,
    };
    let parity = match params.parity.trim().to_ascii_lowercase().as_str() {
        "odd" => serialport::Parity::Odd,
        "even" => serialport::Parity::Even,
        _ => serialport::Parity::None,
    };
    let stop_bits = match parse_u8(&params.stop_bits, 1) {
        2 => serialport::StopBits::Two,
        _ => serialport::StopBits::One,
    };
    let flow = match params.flow.trim().to_ascii_lowercase().as_str() {
        "software" => serialport::FlowControl::Software,
        "hardware" => serialport::FlowControl::Hardware,
        _ => serialport::FlowControl::None,
    };

    let port = serialport::new(port_name, baud)
        .data_bits(data_bits)
        .parity(parity)
        .stop_bits(stop_bits)
        .flow_control(flow)
        .timeout(Duration::from_millis(READ_TIMEOUT_MS))
        .open()
        .map_err(|e| format!("打开 {} 失败: {}", port_name, e))?;

    let reader = port.try_clone().map_err(|e| e.to_string())?;
    let stop = Arc::new(AtomicBool::new(false));
    let hook = auto_close_hook(session.clone(), notifier.clone(), stop.clone());
    spawn_reader(
        session.clone(),
        notifier.clone(),
        Box::new(reader),
        stop.clone(),
        false,
        Some(hook),
    );

    let info = ConnInfo {
        kind: "serial".into(),
        label: format!("{} @ {}", port_name, baud),
        waiting: false,
        local: None,
    };
    let mut s = session.lock_ok();
    s.writer = Some(Arc::new(Mutex::new(
        Box::new(port) as Box<dyn std::io::Write + Send>
    )));
    s.stop = Some(stop);
    s.info = Some(info.clone());
    s.notifier = Some(notifier);
    Ok(info)
}
