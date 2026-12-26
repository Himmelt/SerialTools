//! 数据模型：与 `Tauri2/ui-react/src/types.ts` 一一对应。
//!
//! **配置兼容性是硬约束**：两个外壳共用 `%APPDATA%\SerialTools\serialtools.json`，
//! 因此这里的所有类型都必须
//! - 用 `camelCase` 序列化（与前端 TS 字段名一致）；
//! - 每个字段可缺省（`#[serde(default)]`），旧配置缺失字段时回退默认值；
//! - 枚举的取值字符串与 TS 侧完全一致（`tcp-client`、`delimiter`、…）。
//!
//! 改动任何字段名或枚举取值前，先确认 Tauri2 侧同步修改。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use crate::update::UpdateSource;

// ── 连接参数 ────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "kebab-case")]
pub enum Tab {
    #[default]
    Serial,
    Net,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "kebab-case")]
pub enum NetMode {
    #[default]
    TcpClient,
    TcpServer,
    Udp,
}

/// 串口参数。数值以字符串保存，与前端 Select 的取值一致；
/// 打开串口时再解析成数值，非法值回退到默认档位。
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SerialParams {
    pub port: String,
    pub baud: String,
    pub data_bits: String,
    pub parity: String,
    pub stop_bits: String,
    pub flow: String,
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct NetParams {
    pub mode: NetMode,
    pub host: String,
    pub port: u16,
    /// 本地绑定 IP，留空表示由系统选择
    pub local_host: String,
    /// 本地端口，0 表示由系统自动分配
    pub local_port: u16,
    pub reply_to_source: bool,
}

impl Default for NetParams {
    fn default() -> Self {
        Self {
            mode: NetMode::TcpClient,
            host: "127.0.0.1".into(),
            port: 502,
            local_host: String::new(),
            local_port: 0,
            reply_to_source: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionParams {
    pub serial: SerialParams,
    pub net: NetParams,
}

// ── 日志行 ──────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum LineDir {
    Rx,
    Tx,
    Sys,
}

/// 一行日志。`text` / `hex_text` 由 core 在入队时一次算好，
/// 渲染层直接取用，不在每帧重算编码。
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct LogLine {
    pub id: u64,
    pub dir: LineDir,
    /// 毫秒时间戳
    pub ts: u64,
    /// 文本解码结果（TX 不含结尾符，结尾符单独存 `eol`）
    pub text: String,
    /// 十六进制表示（TX 不含结尾字节）
    pub hex_text: String,
    /// TX 行的结尾符原文（`\r\n` / `\n` / `\r`），用于显示为 CR/LF 标签
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub eol: Option<String>,
}

// ── 断帧规则 ────────────────────────────────────────────────────────────

/// 空闲断帧：每收到一批字节重新计时，静默超过 `idle_ms` 才收帧。
///
/// 与「间隔断帧」的区别：空闲断帧只在数据停顿时切，持续数据流不会切；
/// 默认启用（20 ms），与常见串口助手的分帧时间一致。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct IdleFrameRule {
    pub enabled: bool,
    /// 静默阈值（毫秒）
    #[serde(alias = "gapMs")]
    pub idle_ms: u32,
}

impl Default for IdleFrameRule {
    fn default() -> Self {
        Self {
            enabled: true,
            idle_ms: 20,
        }
    }
}

/// 间隔断帧：从帧首字节起算，满 `interval_ms` 强制收帧（固定窗口）。
///
/// 用于持续数据流也要按固定节奏切分的场景；默认关闭（50 ms）。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct IntervalFrameRule {
    pub enabled: bool,
    pub interval_ms: u32,
}

impl Default for IntervalFrameRule {
    fn default() -> Self {
        Self {
            enabled: false,
            interval_ms: 50,
        }
    }
}

/// 自定义断帧：按起止标记（十六进制字节序列）同步；任一标记可留空。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct CustomFrameRule {
    pub enabled: bool,
    /// 起始标记，如 `"AA 55"`；留空表示从当前缓冲开头成帧
    pub start_hex: String,
    /// 结束标记，如 `"0D 0A"`；留空表示只靠起始标记同步
    pub end_hex: String,
    /// 边界字节是否计入帧内容
    pub include: FrameInclude,
}

impl Default for CustomFrameRule {
    fn default() -> Self {
        Self {
            enabled: false,
            start_hex: String::new(),
            end_hex: String::new(),
            include: FrameInclude::Both,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum FrameInclude {
    Both,
    #[default]
    None,
    Start,
    End,
}

/// 三条断帧规则可同时启用；先命中者切帧。
///
/// 配置迁移：旧版本只有 `gap`（静默间隔）与 `delimiter`（起止标记）两条规则。
/// - `gap` → `idle`（保留阈值，映射为 `gapMs` → `idleMs`）；
/// - `delimiter` → `custom`；
/// - 旧配置两条都关闭时视为「没有配置断帧」，按新默认值（空闲断帧 20 ms 开启）处理，
///   否则旧用户升级后会意外退化成「所有数据续写同一行」。
#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct FrameConfig {
    pub idle: IdleFrameRule,
    pub interval: IntervalFrameRule,
    pub custom: CustomFrameRule,
}

impl<'de> Deserialize<'de> for FrameConfig {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct LegacyGapRule {
            enabled: bool,
            gap_ms: u32,
        }

        #[derive(Deserialize, Default)]
        #[serde(rename_all = "camelCase", default)]
        struct Raw {
            idle: Option<IdleFrameRule>,
            interval: Option<IntervalFrameRule>,
            custom: Option<CustomFrameRule>,
            /// 旧字段：静默间隔
            gap: Option<LegacyGapRule>,
            /// 旧字段：起止标记
            delimiter: Option<CustomFrameRule>,
        }

        let raw = Raw::deserialize(deserializer)?;
        let mut cfg = FrameConfig::default();
        match raw.idle {
            Some(idle) => cfg.idle = idle,
            None => {
                // 旧配置迁移：只有真正启用过 gap 才沿用阈值；
                // 两条规则都关着按新默认值处理（空闲断帧开启）。
                if let Some(gap) = raw.gap {
                    if gap.enabled && gap.gap_ms > 0 {
                        cfg.idle = IdleFrameRule {
                            enabled: true,
                            idle_ms: gap.gap_ms,
                        };
                    }
                }
            }
        }
        if let Some(interval) = raw.interval {
            cfg.interval = interval;
        }
        if let Some(custom) = raw.custom.or(raw.delimiter) {
            cfg.custom = custom;
        }
        Ok(cfg)
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct RecvOptions {
    pub hex: bool,
    pub ts: bool,
    /// 断帧规则：空闲 / 间隔 / 自定义可同时生效，先命中者切帧
    pub frame_rules: FrameConfig,
    pub encoding: String,
    pub paused: bool,
    /// 自动换行；关闭时超长行水平滚动
    pub wrap: bool,
    /// 用标签显示不可见字符（随会话）
    pub invis: bool,
}

impl Default for RecvOptions {
    fn default() -> Self {
        Self {
            hex: false,
            ts: true,
            frame_rules: FrameConfig::default(),
            encoding: "utf-8".into(),
            paused: false,
            wrap: true,
            invis: false,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct SendOptions {
    pub hex: bool,
    pub eol: String,
    pub loop_ms: u32,
    pub timer: bool,
    /// 发送沿用接收编码（默认开）；关闭后改用下面的 `encoding`
    pub use_recv_encoding: bool,
    /// 独立的发送编码（`use_recv_encoding` 关闭时生效）
    pub encoding: String,
    /// 发送框内换行的转换目标（`\r` / `\n` / `\r\n`）；默认 `\n` = 保持现状
    pub newline: String,
    /// 被动断开后持续重连（无人值守日志记录用）；随配置保存
    pub auto_reconnect: bool,
    /// 重连间隔（毫秒）
    pub reconnect_ms: u32,
}

impl Default for SendOptions {
    fn default() -> Self {
        Self {
            hex: false,
            eol: "\\r\\n".into(),
            loop_ms: 1000,
            timer: false,
            use_recv_encoding: true,
            encoding: "utf-8".into(),
            newline: "\\n".into(),
            auto_reconnect: false,
            reconnect_ms: 1000,
        }
    }
}

// ── 会话 ────────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum ConnStatus {
    #[default]
    Idle,
    Waiting,
    Connected,
}

/// 一条待发送的内容：预设、历史、发送框草稿都归一成它。
///
/// 发送设置**随条目走**（不再读会话的发送卡）：这样每条预设可以有自己的
/// HEX / 编码 / 换行符 / 结尾 / 循环间隔。
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct SendItem {
    pub name: Option<String>,
    pub text: String,
    pub hex: bool,
    pub eol: String,
    /// 发送沿用接收编码（默认开）；关闭后改用下面的 `encoding`
    pub use_recv_encoding: bool,
    /// 独立的发送编码
    pub encoding: String,
    /// 发送框内换行的转换目标（`\r` / `\n` / `\r\n`）
    pub newline: String,
    /// 循环发送间隔（毫秒）
    pub loop_ms: u32,
}

/// 条目自带发送设置的默认值：沿用接收编码、UTF8、换行保持原样、循环 1 秒。
///
/// 手写 `Default`（而不是 derive）是为了让旧配置里缺失的新字段也拿到这套默认值：
/// serde 的 `default` 会用这里的实现补齐。
pub fn default_item_send_options() -> (bool, String, String, u32) {
    (true, "utf-8".into(), "\\n".into(), 1000)
}

impl Default for SendItem {
    fn default() -> Self {
        let (use_recv_encoding, encoding, newline, loop_ms) = default_item_send_options();
        Self {
            name: None,
            text: String::new(),
            hex: false,
            eol: String::new(),
            use_recv_encoding,
            encoding,
            newline,
            loop_ms,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Preset {
    pub id: String,
    pub name: Option<String>,
    pub text: String,
    pub hex: bool,
    pub eol: String,
    pub checked: bool,
    pub use_recv_encoding: bool,
    pub encoding: String,
    pub newline: String,
    pub loop_ms: u32,
}

impl Default for Preset {
    fn default() -> Self {
        let (use_recv_encoding, encoding, newline, loop_ms) = default_item_send_options();
        Self {
            id: String::new(),
            name: None,
            text: String::new(),
            hex: false,
            eol: String::new(),
            checked: false,
            use_recv_encoding,
            encoding,
            newline,
            loop_ms,
        }
    }
}

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct HistoryItem {
    pub key: String,
    pub ts: u64,
    pub name: Option<String>,
    pub text: String,
    pub hex: bool,
    pub eol: String,
    pub use_recv_encoding: bool,
    pub encoding: String,
    pub newline: String,
    pub loop_ms: u32,
}

impl Default for HistoryItem {
    fn default() -> Self {
        let (use_recv_encoding, encoding, newline, loop_ms) = default_item_send_options();
        Self {
            key: String::new(),
            ts: 0,
            name: None,
            text: String::new(),
            hex: false,
            eol: String::new(),
            use_recv_encoding,
            encoding,
            newline,
            loop_ms,
        }
    }
}

impl Preset {
    /// 转成待发送项（发送 / 循环都用它）。
    pub fn to_send_item(&self) -> SendItem {
        SendItem {
            name: self.name.clone(),
            text: self.text.clone(),
            hex: self.hex,
            eol: self.eol.clone(),
            use_recv_encoding: self.use_recv_encoding,
            encoding: self.encoding.clone(),
            newline: self.newline.clone(),
            loop_ms: self.loop_ms,
        }
    }
}

impl HistoryItem {
    /// 转成待发送项（发送 / 循环都用它）。
    pub fn to_send_item(&self) -> SendItem {
        SendItem {
            name: self.name.clone(),
            text: self.text.clone(),
            hex: self.hex,
            eol: self.eol.clone(),
            use_recv_encoding: self.use_recv_encoding,
            encoding: self.encoding.clone(),
            newline: self.newline.clone(),
            loop_ms: self.loop_ms,
        }
    }
}

/// 运行时会话：界面直接渲染这个结构。
///
/// `lines` 不放进来——日志体量可达数十万行，由日志缓冲单独持有，
/// 视图按可见区间取用，避免每帧克隆大数组。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Session {
    pub id: String,
    pub name: String,
    /// 双击选项卡改的名字；为空时回退到按端口/模式生成的标签
    pub custom_name: Option<String>,
    /// 录制中的目标文件路径（仅运行时状态，不持久化）
    pub rec_path: Option<String>,
    pub tab: Tab,
    pub params: SessionParams,
    pub status: ConnStatus,
    pub label: String,
    pub rx: u64,
    pub tx: u64,
    pub recv: RecvOptions,
    pub send: SendOptions,
    pub draft: String,
    /// 该实例自己的发送预设（随会话持久化）
    pub presets: Vec<Preset>,
    /// 该实例自己的发送历史（最近 20 条，去重，随会话持久化）
    pub history: Vec<HistoryItem>,
}

impl Default for Session {
    fn default() -> Self {
        Self {
            id: String::new(),
            name: String::new(),
            custom_name: None,
            rec_path: None,
            tab: Tab::Serial,
            params: SessionParams::default(),
            status: ConnStatus::Idle,
            label: String::new(),
            rx: 0,
            tx: 0,
            recv: RecvOptions::default(),
            send: SendOptions::default(),
            draft: String::new(),
            presets: Vec::new(),
            history: Vec::new(),
        }
    }
}

/// 持久化用的会话快照：只含重启后需要恢复的字段。
///
/// 运行时状态（连接状态、暂停、定时发送、日志行、计数）**不持久化**，
/// 恢复时重置为初始值。
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct SessionSnapshot {
    pub name: String,
    pub tab: Tab,
    pub params: SessionParams,
    pub custom_name: Option<String>,
    pub recv: Option<RecvOptions>,
    pub send: Option<SendOptions>,
    pub draft: Option<String>,
    pub presets: Option<Vec<Preset>>,
    pub history: Option<Vec<HistoryItem>>,
}

/// 每个会话保留的发送历史上限（与 Tauri2 `HIST_LIMIT` 一致）。
pub const SESSION_HISTORY_LIMIT: usize = 20;

impl SessionSnapshot {
    /// 从运行时会话导出快照。
    pub fn from_session(s: &Session) -> Self {
        Self {
            name: s.name.clone(),
            tab: s.tab,
            params: s.params.clone(),
            custom_name: s.custom_name.clone(),
            recv: Some(s.recv.clone()),
            send: Some(s.send.clone()),
            draft: Some(s.draft.clone()),
            presets: Some(s.presets.clone()),
            history: Some(s.history.clone()),
        }
    }

    /// 恢复成运行时会话：运行时状态一律取初始值。
    ///
    /// 旧配置缺少 `presets` 时保持空数组；需要全局模板回退的外壳使用
    /// [`Self::into_session_with_presets`]。
    pub fn into_session(self, id: String) -> Session {
        self.into_session_with_presets(id, &[])
    }

    /// 恢复会话，并在快照完全缺少 `presets` 字段时使用 `default_presets`。
    /// `Some([])` 是用户显式保存的空列表，必须保持为空。
    pub fn into_session_with_presets(self, id: String, default_presets: &[Preset]) -> Session {
        let mut recv = self.recv.unwrap_or_default();
        let mut send = self.send.unwrap_or_default();
        // 暂停与定时发送是运行时状态，重启后不能自动继续。
        recv.paused = false;
        send.timer = false;
        let mut history = self.history.unwrap_or_default();
        history.truncate(SESSION_HISTORY_LIMIT);
        let presets = self.presets.unwrap_or_else(|| default_presets.to_vec());
        Session {
            id,
            name: self.name,
            custom_name: self.custom_name,
            tab: self.tab,
            params: self.params,
            recv,
            send,
            draft: self.draft.unwrap_or_default(),
            presets,
            history,
            ..Session::default()
        }
    }
}

// ── 外观：密度、风格预设、主题 ──────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug, Default)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    Light,
    #[default]
    Dark,
    /// 跟随系统：由外壳按当前系统外观决定亮色 / 暗色。
    Auto,
}

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum StyleId {
    V1,
    V2,
    V3,
    V4,
}

/// 密度与细节：这些才是真正驱动外观的参数，风格预设只是把它们一次写好。
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase", default)]
pub struct Density {
    /// 控件高度
    pub ctl_h: f32,
    /// 卡片/行间距
    pub gap: f32,
    /// 分栏间距
    pub pane_gap: f32,
    /// 表单行距
    pub row_gap: f32,
    /// 日志行圆角
    pub log_radius: f32,
    /// 日志行纵向内边距
    pub log_pad_y: f32,
    /// 卡片描边
    pub card_border: bool,
    /// 卡片阴影
    pub card_shadow: bool,
    /// 日志整行淡色底
    pub log_tint: bool,
    /// 方向标签实底
    pub tag_solid: bool,
    /// 胶囊按钮
    pub pill_buttons: bool,
}

impl Default for Density {
    fn default() -> Self {
        density_v3()
    }
}

/// 风格预设写入的全部外观参数：密度细节 + 主题色 + 圆角 + 明暗主题。
#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct StyleValues {
    pub theme: ThemeMode,
    /// 主题强调色，`#rrggbb`
    pub accent: String,
    pub radius: f32,
    #[serde(flatten)]
    pub density: Density,
}

impl Default for StyleValues {
    fn default() -> Self {
        values_v3()
    }
}

impl StyleValues {
    /// 取出密度部分。
    pub fn density(&self) -> Density {
        self.density.clone()
    }
}

#[derive(Clone, Debug)]
pub struct StylePreset {
    pub id: StyleId,
    pub name: &'static str,
    pub desc: &'static str,
    pub values: StyleValues,
}

/// 四套风格预设，数值与 `Tauri2/ui-react/src/types.ts` 的 `STYLE_PRESETS` 保持一致。
///
/// 用函数而非 `const`：元素里含 `String`，const 上下文无法构造。
pub fn style_presets() -> Vec<StylePreset> {
    vec![
        StylePreset {
            id: StyleId::V1,
            name: "极简白",
            desc: "无描边、直角、蓝色强调，靠阴影分层",
            values: StyleValues {
                theme: ThemeMode::Light,
                accent: "#2563eb".into(),
                radius: 0.0,
                density: Density {
                    ctl_h: 32.0,
                    gap: 12.0,
                    pane_gap: 8.0,
                    row_gap: 9.0,
                    log_radius: 0.0,
                    log_pad_y: 2.0,
                    card_border: false,
                    card_shadow: true,
                    log_tint: false,
                    tag_solid: false,
                    pill_buttons: false,
                },
            },
        },
        StylePreset {
            id: StyleId::V2,
            name: "柔和靛紫",
            desc: "大圆角、靛紫强调，日志整行淡色底，胶囊按钮",
            values: StyleValues {
                theme: ThemeMode::Light,
                accent: "#5b4be0".into(),
                radius: 20.0,
                density: Density {
                    ctl_h: 34.0,
                    gap: 14.0,
                    pane_gap: 8.0,
                    row_gap: 11.0,
                    log_radius: 8.0,
                    log_pad_y: 3.0,
                    card_border: false,
                    card_shadow: true,
                    log_tint: true,
                    tag_solid: false,
                    pill_buttons: true,
                },
            },
        },
        StylePreset {
            id: StyleId::V3,
            name: "石墨高对比",
            desc: "细描边、中等圆角、靛紫强调，方向标签为实底方块",
            values: StyleValues {
                theme: ThemeMode::Light,
                accent: "#5b4be0".into(),
                radius: 14.0,
                density: Density {
                    ctl_h: 28.0,
                    gap: 8.0,
                    pane_gap: 6.0,
                    row_gap: 7.0,
                    log_radius: 4.0,
                    log_pad_y: 1.0,
                    card_border: true,
                    card_shadow: false,
                    log_tint: false,
                    tag_solid: true,
                    pill_buttons: false,
                },
            },
        },
        StylePreset {
            id: StyleId::V4,
            name: "暗夜石墨",
            desc: "暗色底、细描边、亮紫强调，适合长时间暗光使用",
            values: StyleValues {
                theme: ThemeMode::Dark,
                accent: "#8879F7".into(),
                radius: 12.0,
                density: Density {
                    ctl_h: 30.0,
                    gap: 10.0,
                    pane_gap: 8.0,
                    row_gap: 8.0,
                    log_radius: 6.0,
                    log_pad_y: 2.0,
                    card_border: true,
                    card_shadow: false,
                    log_tint: true,
                    tag_solid: true,
                    pill_buttons: false,
                },
            },
        },
    ]
}

/// 「石墨高对比」（v3）的密度参数，也是全局默认值。
fn density_v3() -> Density {
    Density {
        ctl_h: 28.0,
        gap: 8.0,
        pane_gap: 6.0,
        row_gap: 7.0,
        log_radius: 4.0,
        log_pad_y: 1.0,
        card_border: true,
        card_shadow: false,
        log_tint: false,
        tag_solid: true,
        pill_buttons: false,
    }
}

/// 「石墨高对比」（v3）的完整外观参数，也是全局默认值。
fn values_v3() -> StyleValues {
    StyleValues {
        theme: ThemeMode::Light,
        accent: "#5b4be0".into(),
        radius: 14.0,
        density: density_v3(),
    }
}

// ── 快捷键 ──────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq, Hash, Debug)]
#[serde(rename_all = "camelCase")]
pub enum ShortcutId {
    NewSession,
    TogglePause,
    FocusSearch,
    ClearLog,
    StopLoops,
    Send,
    ToggleRecord,
    ToggleConfig,
    ToggleRight,
}

/// 可自定义的快捷键动作（鼠标类操作不在此列）。
pub type Shortcuts = HashMap<ShortcutId, String>;

pub fn default_shortcuts() -> Shortcuts {
    use ShortcutId::*;
    HashMap::from([
        (NewSession, "Ctrl+N".to_string()),
        (TogglePause, "Ctrl+P".to_string()),
        (FocusSearch, "Ctrl+F".to_string()),
        (ClearLog, "Ctrl+L".to_string()),
        (StopLoops, "Esc".to_string()),
        (Send, "Ctrl+Enter".to_string()),
        (ToggleRecord, "Ctrl+R".to_string()),
        (ToggleConfig, "Ctrl+,".to_string()),
        (ToggleRight, "Ctrl+\\".to_string()),
    ])
}

pub fn shortcut_label(id: ShortcutId) -> &'static str {
    use ShortcutId::*;
    match id {
        NewSession => "新建接口会话",
        TogglePause => "暂停 / 继续显示",
        FocusSearch => "聚焦搜索",
        ClearLog => "清空日志",
        StopLoops => "停止循环 / 定时发送",
        Send => "发送内容",
        ToggleRecord => "开始 / 停止录制",
        ToggleConfig => "打开 / 关闭设置页",
        ToggleRight => "切换右侧栏",
    }
}

// ── 全局设置 ────────────────────────────────────────────────────────────

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase", default)]
pub struct Settings {
    // 外观（默认即「石墨高对比」预设）
    pub theme: ThemeMode,
    /// 主题强调色，`#rrggbb`
    pub accent: String,
    pub radius: f32,
    #[serde(flatten)]
    pub density: Density,

    pub side_collapsed: bool,
    pub right_collapsed: bool,
    /// 各栏宽度（px），由分界线拖动得到
    pub side_w: f32,
    pub left_w: f32,
    pub right_w: f32,
    /// 右栏「发送预设」占比（0~1），余下给「历史发送」
    pub preset_ratio: f32,
    /// 自动记录日志目录；留空表示应用数据目录下的 logs
    pub log_dir: String,
    /// 录制文件目录；留空表示与自动记录日志同目录
    pub record_dir: String,
    /// 手动点录制按钮时，直接写入录制目录（关闭则弹另存为）
    pub record_direct_manual: bool,
    /// 快捷键录制时，直接写入录制目录（关闭则弹另存为）
    pub record_direct_shortcut: bool,
    /// 可自定义快捷键
    pub shortcuts: Shortcuts,
    /// 在线更新源：GitHub（默认）或 AtomGit（国内可选），不自动切换
    pub update_source: UpdateSource,
    /// 启动时自动检查更新（发现新版本只在标题栏显示红点，不打扰当前工作）
    pub auto_check_update: bool,
    /// 已跳过的版本号（空表示未忽略）；该版本不再提示，新版本发布后恢复
    pub ignored_update_version: String,
    /// 上次成功完成检查更新的时间（Unix 毫秒，0 表示从未检查）
    pub last_update_check_at: i64,
    /// 日志缓冲行数上限，超出丢弃最早的行
    pub log_max_lines: usize,
    /// 日志区字号（px）
    pub log_font_size: f32,
    /// 收发共用：用 CR/LF 等标签显示不可见字符
    pub invis: bool,
    /// 方向标签 TX / RX / SYS 的前景 / 背景色
    pub tag_tx_fg: String,
    pub tag_tx_bg: String,
    pub tag_rx_fg: String,
    pub tag_rx_bg: String,
    pub tag_sys_fg: String,
    pub tag_sys_bg: String,
    /// LF / CR 标签独立配色
    pub lf_fg: String,
    pub lf_bg: String,
    pub cr_fg: String,
    pub cr_bg: String,
    /// 其他不可见字符标签（TAB/NUL…）的文字色 / 背景色
    pub invis_tag_fg: String,
    pub invis_tag_bg: String,
    pub send_height: f32,
    /// 新建实例时的默认预设模板；已有实例各自维护自己的 presets
    pub presets: Vec<Preset>,
    /// 重启后恢复的选项卡
    pub sessions: Vec<SessionSnapshot>,
    pub active_index: usize,
}

impl Default for Settings {
    fn default() -> Self {
        let v = values_v3();
        Self {
            theme: v.theme,
            accent: v.accent,
            radius: v.radius,
            density: v.density,
            side_collapsed: false,
            right_collapsed: false,
            side_w: 196.0,
            left_w: 304.0,
            right_w: 324.0,
            preset_ratio: 0.55,
            log_dir: String::new(),
            record_dir: String::new(),
            record_direct_manual: true,
            record_direct_shortcut: true,
            shortcuts: default_shortcuts(),
            update_source: UpdateSource::GitHub,
            auto_check_update: true,
            ignored_update_version: String::new(),
            last_update_check_at: 0,
            log_max_lines: 3000,
            log_font_size: 12.5,
            invis: false,
            tag_tx_fg: "#5b4be0".into(),
            tag_tx_bg: "#eef0ff".into(),
            tag_rx_fg: "#0f766e".into(),
            tag_rx_bg: "#e6f5f3".into(),
            tag_sys_fg: "#6b7385".into(),
            tag_sys_bg: "#eef0f3".into(),
            lf_fg: "#f59e0b".into(),
            lf_bg: "#3b2f14".into(),
            cr_fg: "#f59e0b".into(),
            cr_bg: "#3b2f14".into(),
            invis_tag_fg: "#f59e0b".into(),
            invis_tag_bg: "#3b2f14".into(),
            send_height: 170.0,
            presets: vec![
                Preset {
                    id: "p1".into(),
                    name: Some("查询版本".into()),
                    text: "AT+VERSION?".into(),
                    hex: false,
                    eol: "\\r\\n".into(),
                    checked: true,
                    ..Preset::default()
                },
                Preset {
                    id: "p2".into(),
                    name: Some("读状态".into()),
                    text: "AT+STATUS?".into(),
                    hex: false,
                    eol: "\\r\\n".into(),
                    checked: true,
                    ..Preset::default()
                },
                Preset {
                    id: "p3".into(),
                    name: Some("读保持寄存器".into()),
                    text: "01 03 00 00 00 02 C4 0B".into(),
                    hex: true,
                    eol: String::new(),
                    checked: true,
                    ..Preset::default()
                },
            ],
            sessions: Vec::new(),
            active_index: 0,
        }
    }
}

/// 分栏尺寸上下限：拖动时统一按这里夹紧，避免某一块被挤没。
pub mod pane {
    pub const SIDE_MIN: f32 = 140.0;
    pub const SIDE_COLLAPSED: f32 = 60.0;
    pub const LEFT_MIN: f32 = 270.0;
    pub const MID_MIN: f32 = 260.0;
    pub const RIGHT_MIN: f32 = 200.0;
    pub const RIGHT_COLLAPSED: f32 = 0.0;
    /// 日志区 / 发送框 / 预设区的最小高度
    pub const LOG_MIN_H: f32 = 140.0;
    pub const SEND_MIN_H: f32 = 110.0;
    pub const PRESET_MIN_H: f32 = 140.0;
}

/// 落盘配置文件的顶层结构。
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct AppConfig {
    /// 旧的全局命令表；现已被各会话的 presets 取代，仅保留以兼容旧配置
    pub commands: Vec<serde_json::Value>,
    pub settings: Settings,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_json_uses_camel_case_keys() {
        let json = serde_json::to_value(Settings::default()).unwrap();
        for key in [
            "sideCollapsed",
            "updateSource",
            "autoCheckUpdate",
            "ignoredUpdateVersion",
            "lastUpdateCheckAt",
            "rightCollapsed",
            "sideW",
            "leftW",
            "rightW",
            "presetRatio",
            "logDir",
            "recordDir",
            "logMaxLines",
            "logFontSize",
            "tagTxFg",
            "sendHeight",
            "activeIndex",
        ] {
            assert!(json.get(key).is_some(), "缺少 camelCase 字段 {key}");
        }
    }

    #[test]
    fn density_is_flattened_into_settings() {
        let json = serde_json::to_value(Settings::default()).unwrap();
        // Density 通过 flatten 展开，不能嵌成子对象
        assert!(json.get("ctlH").is_some());
        assert!(json.get("density").is_none());
    }

    #[test]
    fn missing_fields_fall_back_to_defaults() {
        let s: Settings = serde_json::from_str("{}").unwrap();
        assert_eq!(s.log_max_lines, 3000);
        assert_eq!(s.side_w, 196.0);
        assert_eq!(s.theme, ThemeMode::Light);
    }

    #[test]
    fn theme_mode_accepts_auto() {
        let s: Settings = serde_json::from_str(r#"{"theme":"auto"}"#).unwrap();
        assert_eq!(s.theme, ThemeMode::Auto);
        assert_eq!(serde_json::to_value(ThemeMode::Auto).unwrap(), "auto");
    }

    #[test]
    fn net_mode_uses_kebab_case() {
        let p: NetParams = serde_json::from_str(r#"{"mode":"tcp-server","port":9000}"#).unwrap();
        assert_eq!(p.mode, NetMode::TcpServer);
        assert_eq!(p.port, 9000);
    }

    #[test]
    fn session_defaults_match_tauri_session_ts() {
        let net = NetParams::default();
        assert_eq!(net.port, 502);
        assert_eq!(net.host, "127.0.0.1");
        let recv = RecvOptions::default();
        assert!(recv.frame_rules.idle.enabled);
        assert_eq!(recv.frame_rules.idle.idle_ms, 20);
        assert!(!recv.frame_rules.interval.enabled);
        assert_eq!(recv.frame_rules.interval.interval_ms, 50);
        assert!(!recv.frame_rules.custom.enabled);
        assert_eq!(recv.frame_rules.custom.include, FrameInclude::Both);
        assert_eq!(recv.encoding, "utf-8");
        let send = SendOptions::default();
        assert_eq!(send.eol, "\\r\\n");
        assert_eq!(send.loop_ms, 1000);
        assert!(!send.timer);
        assert!(send.use_recv_encoding, "默认沿用接收编码");
        assert_eq!(send.encoding, "utf-8");
        assert_eq!(send.newline, "\\n", "默认不改动发送框里的换行");
        assert!(!send.auto_reconnect, "默认不自动重连");
        assert_eq!(send.reconnect_ms, 1000);
    }

    #[test]
    fn legacy_frame_rules_migrate_to_idle_and_custom() {
        let cfg: FrameConfig = serde_json::from_str(
            r#"{
                "gap": {"kind": "gap", "enabled": true, "gapMs": 35},
                "delimiter": {"kind": "delimiter", "enabled": true, "startHex": "AA", "endHex": "", "include": "start"}
            }"#,
        )
        .unwrap();
        assert!(cfg.idle.enabled);
        assert_eq!(cfg.idle.idle_ms, 35, "gapMs 迁移为 idleMs");
        assert!(cfg.custom.enabled);
        assert_eq!(cfg.custom.start_hex, "AA");
        assert_eq!(cfg.custom.include, FrameInclude::Start);
        assert!(!cfg.interval.enabled, "间隔断帧是新规则，默认关闭");
        assert_eq!(cfg.interval.interval_ms, 50);
    }

    #[test]
    fn legacy_frame_rules_with_everything_off_use_idle_default() {
        let cfg: FrameConfig = serde_json::from_str(
            r#"{
                "gap": {"enabled": false, "gapMs": 50},
                "delimiter": {"enabled": false, "startHex": "", "endHex": "", "include": "none"}
            }"#,
        )
        .unwrap();
        assert!(cfg.idle.enabled, "旧配置没启用断帧时按新默认打开空闲断帧");
        assert_eq!(cfg.idle.idle_ms, 20);
    }

    #[test]
    fn frame_config_writes_new_keys_only() {
        let json = serde_json::to_value(FrameConfig::default()).unwrap();
        assert_eq!(json["idle"]["idleMs"], 20);
        assert_eq!(json["idle"]["enabled"], true);
        assert_eq!(json["interval"]["intervalMs"], 50);
        assert_eq!(json["interval"]["enabled"], false);
        assert_eq!(json["custom"]["enabled"], false);
        assert!(json.get("gap").is_none());
        assert!(json.get("delimiter").is_none());
    }

    #[test]
    fn restore_resets_runtime_state_and_truncates_history() {
        let mut snap = SessionSnapshot::default();
        snap.recv = Some(RecvOptions {
            paused: true,
            ..RecvOptions::default()
        });
        snap.send = Some(SendOptions {
            timer: true,
            ..SendOptions::default()
        });
        snap.history = Some(
            (0..25)
                .map(|i| HistoryItem {
                    key: format!("k{i}"),
                    ts: i,
                    ..HistoryItem::default()
                })
                .collect(),
        );
        let restored = snap.into_session("s1".into());
        assert!(!restored.recv.paused);
        assert!(!restored.send.timer);
        assert_eq!(restored.history.len(), 20);
        assert_eq!(restored.history[0].key, "k0");
        assert_eq!(restored.history[19].key, "k19");
    }

    #[test]
    fn restore_distinguishes_missing_presets_from_explicit_empty() {
        let template = vec![Preset {
            id: "template".into(),
            ..Preset::default()
        }];
        let missing = SessionSnapshot::default().into_session_with_presets("s1".into(), &template);
        assert_eq!(missing.presets.len(), 1);
        assert_eq!(missing.presets[0].id, "template");

        let explicit_empty = SessionSnapshot {
            presets: Some(Vec::new()),
            ..SessionSnapshot::default()
        }
        .into_session_with_presets("s2".into(), &template);
        assert!(explicit_empty.presets.is_empty());
    }

    #[test]
    fn session_snapshot_round_trip_resets_runtime_state() {
        let mut s = Session::default();
        s.id = "s1".into();
        s.name = "COM3".into();
        s.status = ConnStatus::Connected;
        s.rx = 42;
        let snap = SessionSnapshot::from_session(&s);
        let json = serde_json::to_string(&snap).unwrap();
        let back: SessionSnapshot = serde_json::from_str(&json).unwrap();
        let restored = back.into_session("s1".into());
        // 运行时状态必须重置
        assert_eq!(restored.status, ConnStatus::Idle);
        assert_eq!(restored.rx, 0);
        // 持久化字段必须保留
        assert_eq!(restored.name, "COM3");
    }
}
