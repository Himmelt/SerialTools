//! Windows 串口设备的友好名称。
//!
//! `serialport` 只认得出 USB 串口（给出 VID/PID 与产品名）；虚拟串口、
//! FTDI 的 FTDIBUS 口这类设备它一律报 `Unknown`，界面上就只剩一个
//! 光秃秃的「COM1」。
//!
//! 这里用 SetupAPI 枚举 Ports（COM & LPT）类设备，取设备的友好名称
//! ——设备管理器里显示的那一串，如「HHD Software Bridged Serial Port (COM1)」——
//! 去掉尾部「 (COMx)」后与口名对应，补上 serialport 缺的那一截。

use std::collections::HashMap;

/// 去掉友好名称尾部的「 (COMx)」，只留设备描述。
///
/// 「USB-SERIAL CH340 (COM4)」→「USB-SERIAL CH340」。
/// 括号里不是口名时原样返回。
pub fn strip_port_suffix(text: &str) -> String {
    let trimmed = text.trim();
    let Some(open) = trimmed.rfind(" (") else {
        return trimmed.to_string();
    };
    if !trimmed.ends_with(')') {
        return trimmed.to_string();
    }
    let inside = &trimmed[open + 2..trimmed.len() - 1];
    // 只认「COM3」这种口名，别把别的括号内容也切掉。
    let is_port = inside
        .get(..3)
        .is_some_and(|head| head.eq_ignore_ascii_case("COM"))
        && inside
            .get(3..)
            .is_some_and(|rest| !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()));
    if !is_port {
        return trimmed.to_string();
    }
    trimmed[..open].trim().to_string()
}

/// COM 口名 → 设备友好名称（已去掉尾部「 (COMx)」）。
///
/// 非 Windows 上没有这个概念，返回空表。
#[cfg(not(windows))]
pub fn friendly_names() -> HashMap<String, String> {
    HashMap::new()
}

/// COM 口名 → 设备友好名称（已去掉尾部「 (COMx)」）。
#[cfg(windows)]
pub fn friendly_names() -> HashMap<String, String> {
    use windows::core::{GUID, PCWSTR};
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiDestroyDeviceInfoList, SetupDiEnumDeviceInfo, SetupDiGetClassDevsW, DIGCF_PRESENT,
        SP_DEVINFO_DATA,
    };

    /// Ports（COM & LPT）设备类 GUID。
    const PORTS_CLASS: GUID = GUID::from_u128(0x4d36_e978_e325_11ce_bfc1_08002be10318);

    let mut out: HashMap<String, String> = HashMap::new();
    // SetupAPI 全是 unsafe 调用：整段包起来，任何一步出错就返回已经取到的部分。
    unsafe {
        let Ok(devs) =
            SetupDiGetClassDevsW(Some(&PORTS_CLASS), PCWSTR::null(), None, DIGCF_PRESENT)
        else {
            return out;
        };
        let mut data = SP_DEVINFO_DATA {
            cbSize: std::mem::size_of::<SP_DEVINFO_DATA>() as u32,
            ClassGuid: GUID::from_u128(0),
            DevInst: 0,
            Reserved: 0,
        };
        let mut index = 0u32;
        while SetupDiEnumDeviceInfo(devs, index, &mut data).is_ok() {
            index += 1;
            let Some(name) = device_friendly_name(devs, &data) else {
                continue;
            };
            // 友好名称形如「HHD Software Bridged Serial Port (COM1)」：
            // 尾部括号里是口名，括号前面是设备描述。
            let Some(open) = name.rfind(" (") else {
                continue;
            };
            if !name.ends_with(')') {
                continue;
            }
            let port = name[open + 2..name.len() - 1].trim();
            let desc = strip_port_suffix(&name);
            if desc.is_empty() || !port.to_ascii_uppercase().starts_with("COM") {
                continue;
            }
            out.insert(port.to_string(), desc);
        }
        let _ = SetupDiDestroyDeviceInfoList(devs);
    }
    out
}

/// 取设备的友好名称（SPDRP_FRIENDLYNAME）。
#[cfg(windows)]
unsafe fn device_friendly_name(
    devs: windows::Win32::Devices::DeviceAndDriverInstallation::HDEVINFO,
    data: &windows::Win32::Devices::DeviceAndDriverInstallation::SP_DEVINFO_DATA,
) -> Option<String> {
    use windows::Win32::Devices::DeviceAndDriverInstallation::{
        SetupDiGetDeviceRegistryPropertyW, SPDRP_FRIENDLYNAME,
    };

    let mut size = 0u32;
    // 第一次只为拿长度（必定失败，错误码是 ERROR_INSUFFICIENT_BUFFER）
    let _ = SetupDiGetDeviceRegistryPropertyW(
        devs,
        data,
        SPDRP_FRIENDLYNAME,
        None,
        None,
        Some(&mut size),
    );
    if size == 0 {
        return None;
    }
    // 缓冲区长度由切片长度决定，这里给足（含结尾的 NUL）。
    let mut buf = vec![0u8; size as usize];
    SetupDiGetDeviceRegistryPropertyW(devs, data, SPDRP_FRIENDLYNAME, None, Some(&mut buf), None)
        .ok()?;
    // 注册表里是 UTF-16，尾部有 NUL。
    let units: Vec<u16> = buf
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .take_while(|u| *u != 0)
        .collect();
    let text = String::from_utf16_lossy(&units);
    let text = text.trim();
    (!text.is_empty()).then(|| text.to_string())
}

#[cfg(test)]
mod tests {
    use super::strip_port_suffix;

    #[test]
    fn strip_port_suffix_removes_com_suffix() {
        assert_eq!(
            strip_port_suffix("HHD Software Bridged Serial Port (COM1)"),
            "HHD Software Bridged Serial Port"
        );
        assert_eq!(
            strip_port_suffix("USB-SERIAL CH340 (COM4)"),
            "USB-SERIAL CH340"
        );
        assert_eq!(
            strip_port_suffix("Prolific PL2303GC USB Serial COM Port (COM8)"),
            "Prolific PL2303GC USB Serial COM Port"
        );
    }

    #[test]
    fn strip_port_suffix_keeps_other_brackets() {
        assert_eq!(strip_port_suffix("Foo (Bar)"), "Foo (Bar)");
        assert_eq!(strip_port_suffix("COM1"), "COM1");
        assert_eq!(strip_port_suffix("X (COM)"), "X (COM)");
        assert_eq!(strip_port_suffix("X (COM1x)"), "X (COM1x)");
        assert_eq!(strip_port_suffix("  前后空白  "), "前后空白");
    }
}
