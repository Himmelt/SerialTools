//! 需要跨帧保持的输入控件状态。
//!
//! `InputState` / `SelectState` 都是 `Entity`，必须在有 `Window` 的地方创建一次，
//! 之后每帧复用；这里在开窗时统一建好，外壳按当前会话同步显示值。
//!
//! 同步方向是单向的：**模型 → 控件**只在切换会话 / 切换连接类型时做一次
//! （`set_value` 不触发 `Change` 事件），**控件 → 模型**通过订阅 `InputEvent::Change`
//! 与 `SelectEvent::Confirm` 完成。

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use gpui_kit::component::input::{InputState, TextareaState};
use gpui_kit::*;

use crate::components::{new_select_state, new_textarea_state};
pub use crate::components::{SelectEvent, SelectIcon, SelectOption, StSelectState};
use serialtools_core::update::UpdateSource;

/// 波特率候选（与 Tauri2 的 `BAUDS` 一致）。
pub const BAUDS: [&str; 11] = [
    "1200", "2400", "4800", "9600", "19200", "38400", "57600", "115200", "230400", "460800",
    "921600",
];

pub fn data_bit_options() -> Vec<SelectOption> {
    ["8", "7", "6", "5"]
        .iter()
        .map(|v| SelectOption::simple(*v))
        .collect()
}

pub fn parity_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("none", "无"),
        SelectOption::new("odd", "奇"),
        SelectOption::new("even", "偶"),
    ]
}

pub fn stop_bit_options() -> Vec<SelectOption> {
    ["1", "2"]
        .iter()
        .map(|v| SelectOption::simple(*v))
        .collect()
}

pub fn flow_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("none", "无"),
        SelectOption::new("hardware", "RTS/CTS"),
        SelectOption::new("software", "XON/XOFF"),
    ]
}

pub fn net_mode_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("tcp-client", "TCP 客户端"),
        SelectOption::new("tcp-server", "TCP 服务端"),
        SelectOption::new("udp", "UDP"),
    ]
}

pub fn encoding_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("ascii", "ASCII"),
        SelectOption::new("utf-8", "UTF8"),
        SelectOption::new("gbk", "GBK"),
        SelectOption::new("big5", "BIG5"),
    ]
}

/// 更新源候选：GitHub 与 AtomGit，带各自图标。
pub fn update_source_options() -> Vec<SelectOption> {
    UpdateSource::ALL
        .iter()
        .map(|source| {
            let icon = match source {
                UpdateSource::GitHub => SelectIcon::GitHub,
                UpdateSource::AtomGit => SelectIcon::AtomGit,
            };
            SelectOption::new(source.id(), source.label()).icon(icon)
        })
        .collect()
}

/// 「结尾」候选：无 / \r / \n / \r\n。
pub fn eol_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("", "无"),
        SelectOption::new("\\r", "\\r"),
        SelectOption::new("\\n", "\\n"),
        SelectOption::new("\\r\\n", "\\r\\n"),
    ]
}

/// 「换行符」候选：发送框里的换行统一换成它（没有「无」）。
pub fn newline_options() -> Vec<SelectOption> {
    vec![
        SelectOption::new("\\r", "\\r"),
        SelectOption::new("\\n", "\\n"),
        SelectOption::new("\\r\\n", "\\r\\n"),
    ]
}

/// 串口下拉的候选：只列出系统实际枚举到的端口。
///
/// 配置里保存但已不存在的端口不混进候选列表；触发框会通过
/// [`StSelectState::set_missing_suffix`] 继续显示当前配置并追加灰色「(无效)」。
pub fn port_options(list: &[serialtools_core::PortItem]) -> Vec<SelectOption> {
    list.iter()
        .map(|p| {
            // 口名当主文字，设备友好名作为灰色说明跟在后面：
            // 列表里是「COM1  HHD Software Bridged Serial Port」，选中后触发框里只有「COM1」。
            SelectOption::new(p.name.clone(), p.name.clone()).desc(p.desc.clone())
        })
        .collect()
}

/// 波特率候选：标准值之外，当前会话的自定义值也要在候选里
/// （否则切回下拉模式会显示成空）。
pub fn baud_options(current: &str) -> Vec<SelectOption> {
    let mut out: Vec<SelectOption> = BAUDS.iter().map(|b| SelectOption::simple(*b)).collect();
    if !current.trim().is_empty() && !out.iter().any(|o| o.value.as_ref() == current) {
        out.push(SelectOption::simple(current));
    }
    out
}

/// 本地 IP 下拉的候选：自动 + 本机网卡地址。
///
/// 「自动」对应空字符串（留空 = 由系统按远端地址族自动选择）；
/// 当前值不在本机地址列表里时（配置来自别的机器 / 网卡已拔掉）也要列出来，
/// 否则下拉框里找不到当前值，会显示成空。
pub fn local_ip_options(current: &str, ips: &[String]) -> Vec<SelectOption> {
    let mut out: Vec<SelectOption> = vec![SelectOption::new("", "自动")];
    for ip in ips {
        out.push(SelectOption::simple(ip.clone()));
    }
    if !current.trim().is_empty() && !ips.iter().any(|ip| ip == current) {
        out.push(SelectOption::simple(current.to_string()));
    }
    out
}

/// 全部需要跨帧保持的输入状态。
pub struct Inputs {
    /// 发送框（多行）
    pub draft: Entity<TextareaState>,
    /// 侧栏重命名
    pub rename: Entity<InputState>,
    /// 网络端口 / 本地端口（可直接输入）
    pub net_port: Entity<InputState>,
    pub local_port: Entity<InputState>,
    /// 空闲断帧 / 间隔断帧 / 循环间隔（可直接输入）
    pub idle_ms: Entity<InputState>,
    pub interval_ms: Entity<InputState>,
    pub loop_ms: Entity<InputState>,
    /// 自动重连间隔（可直接输入）
    pub reconnect_ms: Entity<InputState>,
    /// 网络远端 / 监听地址
    pub net_host: Entity<InputState>,
    /// 本地绑定 IP（下拉：自动 + 本机网卡地址）
    pub local_host: Entity<StSelectState>,
    /// 自定义断帧：起始标记
    pub custom_start: Entity<InputState>,
    /// 自定义断帧：结束标记
    pub custom_end: Entity<InputState>,
    /// 新增预设：名称
    pub preset_name: Entity<InputState>,
    /// 新增预设：内容（多行、软换行）
    pub preset_text: Entity<TextareaState>,
    /// 预设弹窗：这条自己的循环间隔（秒）
    pub preset_loop_ms: Entity<InputState>,
    /// 主题色十六进制输入
    pub accent: Entity<InputState>,
    /// 波特率自定义输入（铅笔按钮打开时显示，铅笔按钮在左栏）
    pub baud_custom: Entity<InputState>,

    /// 连接参数锁定标记：连接中 / 已连接时下拉框不可改。
    ///
    /// 下拉控件自己渲染（是个 `Entity`），视图改不到它的字段，
    /// 所以用共享的 `Cell` 让视图写入、控件读取。
    pub conn_locked: Rc<Cell<bool>>,

    /// 发送编码下拉的锁定标记：「使用接收编码」开启时发送编码不生效，下拉置灰。
    pub send_enc_locked: Rc<Cell<bool>>,

    /// 预设弹窗里编码下拉的锁定标记：「使用接收编码」开启时置灰。
    pub preset_enc_locked: Rc<Cell<bool>>,

    /// 更新中心：更新源下拉
    pub update_source: Entity<StSelectState>,
    /// 更新中心：下载中 / 已下载时锁定更新源
    pub update_source_locked: Rc<Cell<bool>>,

    /// 预设卡整张的窗口 bounds（窗口坐标）：历史条目拖到它上面就算「存为预设」。
    pub preset_card_bounds: Rc<Cell<Bounds<Pixels>>>,

    /// 预设各行的窗口上下边界 `(id, top, bottom)`，每帧由行的 `on_prepaint` 重新收集，
    /// 拖动排序时用它把指针位置换算成落点下标。
    pub preset_row_bounds: Rc<RefCell<Vec<(String, f32, f32)>>>,

    pub port: Entity<StSelectState>,
    pub baud: Entity<StSelectState>,
    pub data_bits: Entity<StSelectState>,
    pub parity: Entity<StSelectState>,
    pub stop_bits: Entity<StSelectState>,
    pub flow: Entity<StSelectState>,
    pub net_mode: Entity<StSelectState>,
    pub encoding: Entity<StSelectState>,
    /// 发送卡自己的编码（与接收编码独立）
    pub send_encoding: Entity<StSelectState>,
    pub eol: Entity<StSelectState>,
    /// 发送框内换行的转换目标（\r / \n / \r\n）
    pub newline: Entity<StSelectState>,
    /// 预设弹窗：这条自己的编码
    pub preset_encoding: Entity<StSelectState>,
    /// 预设弹窗：这条自己的结尾
    pub preset_eol: Entity<StSelectState>,
    /// 预设弹窗：这条自己的换行符
    pub preset_newline: Entity<StSelectState>,
}

impl Inputs {
    pub fn new(window: &mut Window, cx: &mut App) -> Self {
        let draft = new_textarea_state(
            window,
            cx,
            "输入要发送的内容；HEX 发送时用空格分隔，如 AA 55 01 02",
        );
        let conn_locked = Rc::new(Cell::new(false));
        let send_enc_locked = Rc::new(Cell::new(false));
        let preset_enc_locked = Rc::new(Cell::new(false));
        let update_source_locked = Rc::new(Cell::new(false));
        let port = new_select_state(Vec::new(), None, Some(conn_locked.clone()), cx);
        port.update(cx, |state, cx| state.set_missing_suffix(Some(" (无效)"), cx));
        let update_source = new_select_state(
            update_source_options(),
            Some("github"),
            Some(update_source_locked.clone()),
            cx,
        );
        update_source.update(cx, |state, cx| state.set_seamless(true, cx));

        Self {
            draft,
            rename: text_state(window, cx, "名称"),
            net_port: text_state(window, cx, "502"),
            local_port: text_state(window, cx, "0"),
            idle_ms: number_state(window, cx, "20", 1, 5_000, 1),
            interval_ms: number_state(window, cx, "50", 1, 5_000, 1),
            loop_ms: seconds_state(window, cx, "1", 10, 60_000, 100),
            reconnect_ms: seconds_state(window, cx, "1", 100, 60_000, 100),
            net_host: text_state(window, cx, "127.0.0.1"),
            custom_start: text_state(window, cx, "如 AA 55，留空从缓冲开头成帧"),
            custom_end: text_state(window, cx, "如 0D 0A"),
            preset_name: text_state(window, cx, "例如：读状态"),
            preset_text: new_textarea_state(window, cx, "AT+STATUS? 或 01 03 00 00"),
            preset_loop_ms: seconds_state(window, cx, "1", 10, 60_000, 100),
            accent: text_state(window, cx, "#5b4be0"),
            baud_custom: text_state(window, cx, "自定义波特率"),
            conn_locked: conn_locked.clone(),
            send_enc_locked: send_enc_locked.clone(),
            preset_enc_locked: preset_enc_locked.clone(),
            update_source,
            update_source_locked,
            preset_card_bounds: Rc::new(Cell::new(Bounds::default())),
            preset_row_bounds: Rc::new(RefCell::new(Vec::new())),
            port,
            baud: new_select_state(baud_options(""), None, Some(conn_locked.clone()), cx),
            data_bits: new_select_state(data_bit_options(), None, Some(conn_locked.clone()), cx),
            parity: new_select_state(parity_options(), None, Some(conn_locked.clone()), cx),
            stop_bits: new_select_state(stop_bit_options(), None, Some(conn_locked.clone()), cx),
            flow: new_select_state(flow_options(), None, Some(conn_locked.clone()), cx),
            net_mode: new_select_state(net_mode_options(), None, Some(conn_locked.clone()), cx),
            encoding: new_select_state(encoding_options(), None, None, cx),
            send_encoding: new_select_state(
                encoding_options(),
                None,
                Some(send_enc_locked.clone()),
                cx,
            ),
            eol: new_select_state(eol_options(), None, None, cx),
            newline: new_select_state(newline_options(), None, None, cx),
            preset_encoding: new_select_state(
                encoding_options(),
                None,
                Some(preset_enc_locked.clone()),
                cx,
            ),
            preset_eol: new_select_state(eol_options(), None, None, cx),
            preset_newline: new_select_state(newline_options(), None, None, cx),
            local_host: new_select_state(
                local_ip_options("", &[]),
                Some(""),
                Some(conn_locked.clone()),
                cx,
            ),
        }
    }
}

fn text_state(window: &mut Window, cx: &mut App, placeholder: &str) -> Entity<InputState> {
    let placeholder: SharedString = placeholder.to_string().into();
    cx.new(|cx| InputState::new(window, cx).placeholder(placeholder))
}

/// 数值输入状态：正整数、带步进上下限（失焦自动收敛到范围内）。
///
/// `pattern` 限制只能输入数字（小数会被拒绝，模型侧是 `u32`）；
/// `step/min/max` 交给 gpui-kit 的 `NumberInput` 做步进、边界禁用与失焦 clamp。
fn number_state(
    window: &mut Window,
    cx: &mut App,
    placeholder: &str,
    min: u32,
    max: u32,
    step: u32,
) -> Entity<InputState> {
    let placeholder: SharedString = placeholder.to_string().into();
    let pattern = regex::Regex::new(r"^\d+$").expect("正整数正则");
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .pattern(pattern)
            .step(step as f64)
            .min(min as f64)
            .max(max as f64)
    })
}

/// 秒（可带小数）的数值输入状态：上下限与步进按毫秒给出，内部换算成秒。
///
/// 与 [`number_state`] 的差别只在 `pattern`：允许一个小数点，
/// 模型侧仍然是毫秒整数（由 `left_column::parse_seconds` 换算）。
fn seconds_state(
    window: &mut Window,
    cx: &mut App,
    placeholder: &str,
    min_ms: u32,
    max_ms: u32,
    step_ms: u32,
) -> Entity<InputState> {
    let placeholder: SharedString = placeholder.to_string().into();
    let pattern = regex::Regex::new(r"^\d+(\.\d+)?$").expect("秒数正则");
    cx.new(|cx| {
        InputState::new(window, cx)
            .placeholder(placeholder)
            .pattern(pattern)
            .step(step_ms as f64 / 1000.0)
            .min(min_ms as f64 / 1000.0)
            .max(max_ms as f64 / 1000.0)
    })
}

#[cfg(test)]
mod tests {
    use super::{local_ip_options, port_options};

    #[test]
    fn port_options_only_list_real_ports() {
        let list = vec![serialtools_core::PortItem {
            name: "COM1".into(),
            desc: String::new(),
            detail: String::new(),
        }];
        // 配置里保存的 COM9 已不存在：候选里只保留真实端口，旧值不出现在列表里。
        let options = port_options(&list);
        assert_eq!(options.len(), 1);
        assert_eq!(&*options[0].value, "COM1");
    }

    #[test]
    fn port_options_keep_desc_for_real_port() {
        let list = vec![serialtools_core::PortItem {
            name: "COM1".into(),
            desc: "USB-SERIAL".into(),
            detail: String::new(),
        }];
        let options = port_options(&list);
        assert_eq!(options.len(), 1);
        // 主文字只有口名，友好名是灰色说明
        assert_eq!(&*options[0].label, "COM1");
        assert_eq!(options[0].desc.as_deref(), Some("USB-SERIAL"));
    }

    #[test]
    fn local_ip_options_start_with_auto() {
        let options = local_ip_options("", &["192.168.1.10".into(), "127.0.0.1".into()]);
        assert_eq!(options.len(), 3);
        assert_eq!(&*options[0].value, "");
        assert_eq!(&*options[0].label, "自动");
        assert_eq!(&*options[1].value, "192.168.1.10");
        assert_eq!(&*options[2].value, "127.0.0.1");
    }

    #[test]
    fn local_ip_options_keep_current_when_missing() {
        // 旧配置里的地址不在本机网卡上，也要出现在候选里，否则下拉显示成空
        let options = local_ip_options("10.0.0.9", &["192.168.1.10".into()]);
        assert_eq!(options.len(), 3);
        assert_eq!(&*options[2].value, "10.0.0.9");
    }

    #[test]
    fn local_ip_options_do_not_duplicate_current() {
        let options = local_ip_options("192.168.1.10", &["192.168.1.10".into()]);
        assert_eq!(options.len(), 2);
    }
}
