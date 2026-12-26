//! ???????????????????????????

use serde::{Deserialize, Serialize};

use super::frame::FrameConfig;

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
