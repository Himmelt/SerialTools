//! 应用模型：会话、连接、发送、预设与历史、设置、落盘。
//!
//! 这里是外壳唯一的可变状态源。视图（`AppShell` 与各面板）只读模型，所有操作都通过
//! 模型的方法落到 `core::Registry`，再把结果写回模型并 `notify`。
//!
//! 行为参照 `Tauri2/ui-react/src/store.tsx`，差别在于：
//! - 断帧、解码、行组装已经在 core 完成，模型只负责把批次送进日志面板并落盘；
//! - 数据面（RX 批次）从读线程直接进 [`LogInbox`]，不经过 UI 线程；
//!   状态面（打开 / 断开 / 回到监听）走一条低频通道回到 UI 线程。
//!
//! 日志面板每个会话一个：各自的虚拟列表、各自的收件箱与合并定时器。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant};

use gpui_kit::base::async_util::{unbounded, Receiver, Sender};
use gpui_kit::*;

use serialtools_core::event::{CoreEvent, Notifier, RxBatch};
use serialtools_core::types::{
    AppConfig, ConnStatus, NetMode, NetParams, Preset, RecvOptions, SendItem, SendOptions,
    SerialParams, Session, SessionSnapshot, Settings, ShortcutId, StyleId, Tab, ThemeMode,
};
use serialtools_core::update::{
    self, DownloadError, DownloadedUpdate, ShellVariant, UpdateErrorFrom, UpdateMachine,
    UpdatePhase, UpdateSource,
};
use serialtools_core::{
    next_line_id, ActiveWork, ExitReport, ExportFormat, ExportOptions, HistoryFile, PortItem,
    RawRecord, RecordKind, RecordingDb, Registry,
};

use crate::dlog;
use crate::theme;
use crate::views::util;
use crate::views::LogPanel;

/// 发送历史最多保留条数（与 Tauri2 的 `HIST_LIMIT` 一致）。
pub const HIST_LIMIT: usize = 20;
/// 配置落盘防抖。
pub const PERSIST_DEBOUNCE: Duration = Duration::from_millis(400);
/// 顶部页面。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum Page {
    #[default]
    Session,
    Config,
    History,
}

/// 设置页页签。
#[derive(Clone, Copy, PartialEq, Eq, Debug, Default)]
pub enum SettingsTab {
    #[default]
    Appearance,
    Storage,
    Log,
    Shortcuts,
    About,
}

impl SettingsTab {
    pub fn label(self) -> &'static str {
        match self {
            Self::Appearance => "软件外观",
            Self::Storage => "数据与存储",
            Self::Log => "日志外观",
            Self::Shortcuts => "快捷键",
            Self::About => "关于",
        }
    }

    pub fn all() -> [SettingsTab; 5] {
        [
            Self::Appearance,
            Self::Storage,
            Self::Log,
            Self::Shortcuts,
            Self::About,
        ]
    }
}

/// 需要用户确认的操作。
#[derive(Clone, Debug, PartialEq)]
pub enum ConfirmRequest {
    /// 退出应用：仍有活动连接或录制任务（由 Core 的 active_work 统一判定）
    ExitApp { active: ActiveWork },
    /// 关闭选项卡：该会话仍在连接 / 监听
    CloseSession {
        id: String,
        name: String,
        waiting: bool,
        /// 是否仍在连接 / 监听中（false 表示普通未连接选项卡）
        open: bool,
    },
    /// 删除预设
    DeletePreset { id: String, name: String },
    /// 删除一条发送历史
    DeleteHistoryItem { key: String, name: String },
    /// 删除历史文件
    DeleteHistoryFile { path: String, name: String },
    /// 清空全部历史文件
    ClearHistoryFiles { count: usize },
}

impl ConfirmRequest {
    pub fn title(&self) -> String {
        match self {
            Self::ExitApp { active } => {
                let c = active.connection_count();
                let r = active.recording_count();
                match (c, r) {
                    (1, 0) => "有 1 个接口仍在连接中".into(),
                    (0, 1) => "有 1 个录制任务仍在进行中".into(),
                    (0, r) => format!("有 {r} 个录制任务仍在进行中"),
                    (c, 0) => format!("有 {c} 个接口仍在连接/监听中"),
                    (1, 1) => "有 1 个接口仍在连接中，1 个录制任务进行中".into(),
                    (c, r) => format!("有 {c} 个接口仍在连接/监听中，{r} 个录制任务进行中"),
                }
            }
            Self::CloseSession { open: true, .. } => "强制关闭选项卡？".into(),
            Self::CloseSession { open: false, .. } => "关闭选项卡？".into(),
            Self::DeletePreset { .. } => "删除预设？".into(),
            Self::DeleteHistoryItem { .. } => "删除历史？".into(),
            Self::DeleteHistoryFile { .. } => "删除这个历史文件？".into(),
            Self::ClearHistoryFiles { count } => {
                if *count == 1 {
                    "清空 1 个历史文件？".into()
                } else {
                    format!("清空 {count} 个历史文件？")
                }
            }
        }
    }

    pub fn description(&self) -> String {
        match self {
            Self::ExitApp { .. } => "退出会断开所有连接并结束录制；会先保存配置、刷写原始日志与录制文件。\n\n确定关闭并退出吗？".into(),
            Self::CloseSession {
                name,
                waiting,
                open: true,
                ..
            } => format!(
                "「{name}」仍处于{}状态。关闭选项卡会先断开连接。",
                if *waiting { "监听中" } else { "连接" }
            ),
            Self::CloseSession {
                name,
                open: false,
                ..
            } => format!("确定关闭「{name}」选项卡吗？该会话的配置与发送预设会被移除。"),
            Self::DeletePreset { name, .. } => format!("确定删除预设「{name}」吗？"),
            Self::DeleteHistoryItem { name, .. } => format!("确定删除历史「{name}」吗？"),
            Self::DeleteHistoryFile { name, .. } => {
                format!("「{name}」将被删除，无法恢复。")
            }
            Self::ClearHistoryFiles { .. } => {
                "日志与录制文件将被全部删除，无法恢复。".into()
            }
        }
    }

    pub fn confirm_text(&self) -> &'static str {
        match self {
            Self::ExitApp { .. } => "关闭并退出",
            Self::CloseSession { open: true, .. } => "断开并关闭",
            Self::CloseSession { open: false, .. } => "关闭",
            Self::DeletePreset { .. } => "删除",
            Self::DeleteHistoryItem { .. } => "删除",
            Self::DeleteHistoryFile { .. } | Self::ClearHistoryFiles { .. } => "删除",
        }
    }
}

enum UpdateDownloadMsg {
    Progress(u64, u64, u64),
    Verifying(u64),
    Done(u64, Result<DownloadedUpdate, DownloadError>),
}

/// 导出对象：当前会话的自动日志，或历史页里的某个原始日志库文件。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ExportTarget {
    Auto { sid: String },
    File { path: String },
}

/// 导出选项对话框的临时状态（文本化选项只在导出时生效）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportDialogState {
    pub target: ExportTarget,
    pub default_name: String,
    pub start_dir: String,
    pub format_hex: bool,
    pub encoding: String,
    pub with_ts: bool,
    pub with_kind: bool,
    pub include_sys: bool,
}

/// 导出对话框里可切换的布尔项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportFlag {
    Ts,
    Kind,
    Sys,
}

// ── 模型 ────────────────────────────────────────────────────────────────

/// 弹窗正在编辑哪一条：`None` 表示新增。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ItemRef {
    Preset(String),
    History(String),
}

/// 新增 / 编辑预设（历史同界面）的表单状态。
///
/// 发送设置（HEX / 编码 / 换行符 / 结尾 / 间隔）随条目走，这里是它们的编辑副本；
/// 这些设置不属于当前会话的发送选项。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresetFormState {
    pub open: bool,
    pub editing: Option<ItemRef>,
    /// 打开时需要回填到输入框的内容（名称 / 内容）；由外壳的 `sync_inputs` 消费一次
    pub prefill: Option<(String, String)>,
    pub hex: bool,
    pub use_recv_encoding: bool,
    pub encoding: String,
    pub newline: String,
    pub eol: String,
    pub loop_ms: u32,
}

impl Default for PresetFormState {
    fn default() -> Self {
        Self {
            open: false,
            editing: None,
            prefill: None,
            hex: false,
            use_recv_encoding: true,
            encoding: "utf-8".into(),
            newline: "\\n".into(),
            eol: "\\r\\n".into(),
            loop_ms: 1000,
        }
    }
}

impl PresetFormState {
    pub fn open_form(&mut self) {
        self.open = true;
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }
}

/// 预设 / 历史条目的拖动现场。
#[derive(Clone, Debug, PartialEq)]
pub enum DragSource {
    Preset { id: String },
    History { key: String },
}

#[derive(Clone, Debug)]
pub struct ItemDrag {
    pub source: DragSource,
    /// 按下时的指针 y（窗口坐标）
    pub start_y: f32,
    /// 指针当前 y
    pub pointer_y: f32,
    /// 是否已经拖动过（超过阈值）
    pub moved: bool,
    /// 历史条目拖到预设卡片上方
    pub over_preset_card: bool,
}

/// 重命名输入框的鼠标现场状态。
///
/// 用来区分两种「在框外松开左键」：
/// - 点击输入框外面 → 提交改名
/// - 从框内按住拖选文本、拖到框外才松开 → 那是文本选择，不提交
///
/// 只看抬起的位置分不出来，得记住「按下」发生在哪。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenamePressState {
    /// 最近一次鼠标按下是否落在输入框内。
    pressed_inside: bool,
}

impl RenamePressState {
    /// 按下发生在框内（可能是拖选文本的起点）。
    pub fn press_inside(&mut self) {
        self.pressed_inside = true;
    }

    /// 按下发生在框外。清掉标记，兜底防止框内松手的事件被吞后标记残留。
    pub fn press_outside(&mut self) {
        self.pressed_inside = false;
    }

    /// 在框内松开左键（普通点击 / 框内拖选）。
    pub fn release_inside(&mut self) {
        self.pressed_inside = false;
    }

    /// 在框外松开左键。
    ///
    /// 返回 `true` 表示这次是「从框内拖选文本到外面松手」，不该提交改名。
    /// 无论结果如何，标记都会被清掉。
    pub fn take_outside_release(&mut self) -> bool {
        std::mem::take(&mut self.pressed_inside)
    }
}

/// 侧栏会话行拖动排序的现场状态。
#[derive(Clone, Debug)]
struct SessionDrag {
    id: String,
    start_index: usize,
    start_y: f32,
    pointer_x: f32,
    pointer_y: f32,
    moved: bool,
}

/// 侧栏会话行高度 + 行间距（拖拽换位步长）。
const SESSION_ROW_STEP: f32 = 32.0;
/// 超过该位移才算拖动，避免普通点击误触排序。
const SESSION_DRAG_THRESHOLD: f32 = 4.0;

/// 应用模型。
pub struct AppModel {
    registry: Arc<Registry>,
    settings: Settings,
    sessions: Vec<Session>,
    active_id: String,
    page: Page,
    ports: Vec<PortItem>,
    toast: Option<SharedString>,
    toast_task: Option<Task<()>>,
    confirm: Option<ConfirmRequest>,
    /// 每会话一个日志面板
    panels: HashMap<String, Entity<LogPanel>>,
    /// 循环发送任务：键是 `会话|发送项`
    loops: HashMap<String, Task<()>>,
    /// 定时发送任务：键是会话 id
    timers: HashMap<String, (u64, Task<()>)>,
    /// 自动重连任务：键是会话 id（被动断开后按间隔重试）
    reconnects: HashMap<String, (u64, Task<()>)>,
    /// 用户主动断开 / 关闭的会话：这些会话不触发自动重连
    user_closed: HashSet<String>,
    /// 本次运行里「被动断开过」的会话：只有这些会话才允许自动重连
    /// （启动时就是未连接状态的会话不会自己连上去）
    passive_lost: HashSet<String>,
    /// 发送中的会话：同一会话不并发写
    sending: HashSet<String>,
    /// 正在后台打开连接的会话（防止重复点击，同时让界面显示“连接中”）
    connecting: HashSet<String>,
    status_tx: Sender<CoreEvent>,
    _status_task: Task<()>,
    persist_task: Option<Task<()>>,
    legacy_commands: Vec<serde_json::Value>,
    next_session_no: usize,
    tz_min: i32,
    /// 设置页页签
    pub settings_tab: SettingsTab,
    /// 正在等待录入的快捷键
    pub capturing: Option<ShortcutId>,
    /// 右栏「新增预设」表单的局部状态。
    pub preset_form: PresetFormState,
    /// 右栏条目（预设 / 历史）的拖动现场
    pub item_drag: Option<ItemDrag>,
    /// 刚拖完的一次点击要忽略（避免拖完触发填充 / 按钮）
    suppress_item_click: bool,
    /// 侧栏正在重命名的会话
    pub renaming: Option<String>,
    /// 波特率是否走自定义输入（铅笔按钮切换）；切会话时复位。
    pub baud_custom: bool,
    /// 重命名输入框的鼠标现场状态（按下是否发生在框内）。
    pub rename_press: RenamePressState,
    /// 本机网卡地址缓存（「本地 IP」下拉的候选）；切到网络页时刷新。
    pub local_ips: Vec<String>,
    /// 设置页展示的默认目录（启动时取一次）
    pub default_dirs: serialtools_core::Dirs,
    /// 历史日志页：日志目录 + 录制目录里的文件
    history_files: Vec<HistoryFile>,
    /// 导出选项对话框（None 表示未打开）
    pub export_dialog: Option<ExportDialogState>,
    /// 「自定义断帧」配置弹窗是否打开
    pub custom_framing_open: bool,
    /// 更新状态机（UI 无关逻辑全部在 Core / UpdateKit 里；外壳只渲染与转发）
    updater: UpdateMachine,
    /// 当前下载任务的取消标记
    update_cancel: Option<Arc<AtomicBool>>,
    /// 本次下载开始时间（算速度 / 剩余时间）
    pub update_started_at: Option<Instant>,
    /// 重启前确认浮层是否打开（存在活动连接或正在录制时）
    pub update_confirm_open: bool,
    /// 安装进度浮层是否打开
    pub update_busy: bool,
    /// 安装步骤进度（已完成的步骤数）
    pub update_install_step: usize,
    /// 安装步骤文案里展示的当前版本 / 目标版本
    pub update_install_from: String,
    pub update_install_to: String,
    /// 处于「暂停录制」状态的会话 id 集合
    recording_paused: HashSet<String>,
    /// 正在拖动排序的侧栏会话
    session_drag: Option<SessionDrag>,
    /// 拖动结束后抑制紧随其后的 click（避免松手时误切换会话）
    suppress_session_click: bool,
}

static SESSION_SEQ: AtomicU64 = AtomicU64::new(1);

fn new_session_id() -> String {
    format!(
        "s{}-{}",
        util::now_ms(),
        SESSION_SEQ.fetch_add(1, Ordering::Relaxed)
    )
}

/// 与 Tauri2 `refreshPorts` 一致：只给当前没有端口的串口会话补第一个候选。
fn apply_first_serial_port(sessions: &mut [Session], ports: &[serialtools_core::PortItem]) {
    let Some(first) = ports.first().map(|p| p.name.clone()) else {
        return;
    };
    for s in sessions {
        if s.tab == Tab::Serial && s.params.serial.port.trim().is_empty() {
            s.params.serial.port = first.clone();
        }
    }
}

fn default_serial() -> SerialParams {
    SerialParams {
        port: String::new(),
        baud: "115200".into(),
        data_bits: "8".into(),
        parity: "none".into(),
        stop_bits: "1".into(),
        flow: "none".into(),
    }
}

/// 「打开目录」的目标路径：自定义优先，留空用默认目录；都为空返回 `None`。
fn resolve_dir(configured: &str, default: &str) -> Option<String> {
    let path = if configured.trim().is_empty() {
        default
    } else {
        configured
    };
    let path = path.trim();
    (!path.is_empty()).then(|| path.to_string())
}

/// 导出默认文件名：`[端口] 2026-12-12_173012.log`（与 Tauri2 的导出命名一致）。
fn export_file_name(label: &str) -> String {
    export_file_name_at(label, &util::now_stamp())
}

/// 按给定时间戳拼导出文件名；时间戳格式见 [`util::now_stamp`]。
fn export_file_name_at(label: &str, stamp: &str) -> String {
    let safe: String = label
        .chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .take(24)
        .collect();
    let safe = safe.trim();
    let safe = if safe.is_empty() { "log" } else { safe };

    let (date, time) = stamp.split_once(' ').unwrap_or((stamp, ""));
    let hhmmss: String = time.chars().filter(char::is_ascii_digit).take(6).collect();
    format!("[{safe}] {date}_{hhmmss}.log")
}

/// 把原始日志库按选项导出到目标文本文件（供后台任务调用）。
fn export_raw_to_path(
    src: &str,
    dest: &str,
    opts: &ExportOptions,
) -> Result<serialtools_core::ExportStats, String> {
    use std::io::Write as _;
    let file = std::fs::File::create(dest).map_err(|e| format!("创建 {} 失败: {e}", dest))?;
    let mut writer = std::io::BufWriter::new(file);
    let stats = serialtools_core::export_raw_db(src, &mut writer, opts)?;
    writer.flush().map_err(|e| e.to_string())?;
    Ok(stats)
}

fn make_session(name: &str, presets: &[Preset]) -> Session {
    Session {
        id: new_session_id(),
        name: name.to_string(),
        params: serialtools_core::types::SessionParams {
            serial: default_serial(),
            net: NetParams::default(),
        },
        presets: presets.to_vec(),
        ..Session::default()
    }
}

/// 旧配置里的串口参数可能是空串：补齐成默认档位，避免下拉框显示空白。
fn normalize_session(s: &mut Session) {
    let serial = &mut s.params.serial;
    if serial.baud.trim().is_empty() {
        serial.baud = "115200".into();
    }
    if serial.data_bits.trim().is_empty() {
        serial.data_bits = "8".into();
    }
    if serial.parity.trim().is_empty() {
        serial.parity = "none".into();
    }
    if serial.stop_bits.trim().is_empty() {
        serial.stop_bits = "1".into();
    }
    if serial.flow.trim().is_empty() {
        serial.flow = "none".into();
    }
    if s.send.loop_ms < 10 {
        s.send.loop_ms = 1000;
    }
}

impl AppModel {
    pub fn new(registry: Arc<Registry>, config: AppConfig, cx: &mut Context<Self>) -> Self {
        let settings = config.settings;
        let legacy_commands = config.commands;

        // 会话：优先恢复配置里的选项卡，没有就建一个默认会话
        let mut sessions: Vec<Session> = settings
            .sessions
            .iter()
            .cloned()
            .map(|snap| snap.into_session_with_presets(new_session_id(), &settings.presets))
            .collect();
        if sessions.is_empty() {
            sessions.push(make_session("接口 1", &settings.presets));
        }
        for s in &mut sessions {
            normalize_session(s);
            if s.name.trim().is_empty() {
                s.name = "接口".into();
            }
        }
        let idx = settings.active_index.min(sessions.len().saturating_sub(1));
        let active_id = sessions[idx].id.clone();

        let tz_min = (jiff::ZonedDateTime::now().offset().seconds() / 60) as i32;
        let (status_tx, status_rx) = unbounded::<CoreEvent>();
        let status_task = Self::spawn_status_task(status_rx, cx);

        let ports = match Registry::list_ports() {
            Ok(list) => list,
            Err(e) => {
                eprintln!("[serialtools] 枚举串口失败：{e}");
                Vec::new()
            }
        };
        // 首次启动把第一个可用串口填进去
        apply_first_serial_port(&mut sessions, &ports);
        let default_dirs = registry.default_dirs();
        let update_prefs = update::prefs_from_settings(&settings);
        let next_session_no = sessions.len() + 1;

        Self {
            registry,
            settings,
            sessions,
            active_id,
            page: Page::Session,
            ports,
            toast: None,
            toast_task: None,
            confirm: None,
            panels: HashMap::new(),
            loops: HashMap::new(),
            timers: HashMap::new(),
            reconnects: HashMap::new(),
            user_closed: HashSet::new(),
            passive_lost: HashSet::new(),
            sending: HashSet::new(),
            connecting: HashSet::new(),
            status_tx,
            _status_task: status_task,
            persist_task: None,
            legacy_commands,
            next_session_no,
            tz_min,
            settings_tab: SettingsTab::default(),
            capturing: None,
            preset_form: PresetFormState::default(),
            item_drag: None,
            suppress_item_click: false,
            renaming: None,
            baud_custom: false,
            rename_press: RenamePressState::default(),
            local_ips: serialtools_core::local_ips(),
            default_dirs,
            history_files: Vec::new(),
            export_dialog: None,
            custom_framing_open: false,
            updater: UpdateMachine::new(update_prefs),
            update_cancel: None,
            update_started_at: None,
            update_confirm_open: false,
            update_busy: false,
            update_install_step: 0,
            update_install_from: String::new(),
            update_install_to: String::new(),
            recording_paused: HashSet::new(),
            session_drag: None,
            suppress_session_click: false,
        }
    }

    fn spawn_status_task(rx: Receiver<CoreEvent>, cx: &mut Context<Self>) -> Task<()> {
        cx.spawn(async move |this, cx| {
            while let Ok(ev) = rx.recv().await {
                let alive = this
                    .update(cx, |model, cx| model.apply_core_event(ev, cx))
                    .is_ok();
                if !alive {
                    break;
                }
            }
        })
    }

    // ── 只读访问 ────────────────────────────────────────────────────────

    pub fn settings(&self) -> &Settings {
        &self.settings
    }

    pub fn sessions(&self) -> &[Session] {
        &self.sessions
    }

    pub fn active_id(&self) -> &str {
        &self.active_id
    }

    pub fn active(&self) -> Option<&Session> {
        self.session(&self.active_id)
    }

    pub fn session(&self, id: &str) -> Option<&Session> {
        self.sessions.iter().find(|s| s.id == id)
    }

    fn session_mut(&mut self, id: &str) -> Option<&mut Session> {
        self.sessions.iter_mut().find(|s| s.id == id)
    }

    pub fn page(&self) -> Page {
        self.page
    }

    /// 当前已创建的日志面板，供窗口级输入适配层按会话定位。
    pub fn panel_entities(&self) -> &HashMap<String, Entity<LogPanel>> {
        &self.panels
    }

    pub fn ports(&self) -> &[PortItem] {
        &self.ports
    }

    pub fn toast_text(&self) -> Option<&SharedString> {
        self.toast.as_ref()
    }

    pub fn confirm(&self) -> Option<&ConfirmRequest> {
        self.confirm.as_ref()
    }

    /// 仍在连接 / 监听中的会话数。
    /// 退出 / 更新重启前需要确认的活动工作（Core 统一口径：活动连接 + 未停止的录制）。
    pub fn active_work(&self) -> ActiveWork {
        self.registry.active_work()
    }

    /// 侧栏显示的会话名。
    pub fn display_name(s: &Session) -> String {
        if let Some(custom) = s.custom_name.as_deref().map(str::trim) {
            if !custom.is_empty() {
                return custom.to_string();
            }
        }
        match s.tab {
            Tab::Serial => {
                if s.params.serial.port.trim().is_empty() {
                    s.name.clone()
                } else {
                    s.params.serial.port.clone()
                }
            }
            Tab::Net => {
                let p = &s.params.net;
                match p.mode {
                    serialtools_core::NetMode::Udp => format!("UDP :{}", p.port),
                    serialtools_core::NetMode::TcpServer => format!("监听 :{}", p.port),
                    _ => format!("TCP :{}", p.port),
                }
            }
        }
    }

    /// 当前会话的 TX 计数与 RX 计数（RX 来自该会话日志面板累计的原始字节）。
    pub fn io_stats(&self, id: &str, cx: &App) -> (u64, u64) {
        let rx = self
            .panels
            .get(id)
            .map(|p| p.read(cx).total_bytes())
            .unwrap_or(0);
        let tx = self.session(id).map(|s| s.tx).unwrap_or(0);
        (rx, tx)
    }

    /// 循环发送中的键列表（右栏据此显示「循环中」）。
    pub fn is_looping(&self, sid: &str, item: &SendItem) -> bool {
        self.loops.contains_key(&loop_key(sid, item))
    }

    // ── 页面 / 会话 ────────────────────────────────────────────────────

    pub fn set_page(&mut self, page: Page, cx: &mut Context<Self>) {
        if self.page != page {
            self.page = page;
            cx.notify();
        }
    }

    /// 该会话是否正在后台建立连接。
    pub fn is_connecting(&self, id: &str) -> bool {
        self.connecting.contains(id)
    }

    pub fn toggle_config_page(&mut self, cx: &mut Context<Self>) {
        let next = if self.page == Page::Config {
            Page::Session
        } else {
            Page::Config
        };
        self.set_page(next, cx);
    }

    /// 打开 / 收起历史日志页（每次打开都重新扫描目录）。
    pub fn toggle_history_page(&mut self, cx: &mut Context<Self>) {
        if self.page == Page::History {
            self.set_page(Page::Session, cx);
        } else {
            self.page = Page::History;
            self.reload_history(cx);
        }
    }

    /// 重新扫描日志 / 录制目录。
    pub fn reload_history(&mut self, cx: &mut Context<Self>) {
        self.history_files = self.registry.history_list().unwrap_or_default();
        cx.notify();
    }

    pub fn history_files(&self) -> &[HistoryFile] {
        &self.history_files
    }

    /// 用系统关联程序打开一个历史日志：原始库先按默认选项导出成临时文本再打开。
    pub fn open_history_file(&mut self, path: &str, cx: &mut Context<Self>) {
        if !std::path::Path::new(path).exists() {
            self.toast("文件已不存在，刷新试试", cx);
            return;
        }
        self.open_raw_as_text(path.to_string(), "history", "utf-8", cx);
    }

    /// 把原始日志库按默认选项导出为临时文本，再交给系统关联程序打开。
    fn open_raw_as_text(&mut self, src: String, tag: &str, encoding: &str, cx: &mut Context<Self>) {
        let tmp = std::env::temp_dir().join(format!(
            "serialtools-{tag}-{}.log",
            util::now_stamp().replace([':', ' '], "-")
        ));
        let dest = tmp.to_string_lossy().into_owned();
        let opts = ExportOptions {
            format: ExportFormat::Text,
            encoding: encoding.to_string(),
            with_ts: true,
            with_kind: true,
            include_sys: true,
            tz_offset_minutes: self.tz_min,
        };
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { export_raw_to_path(&src, &dest, &opts) })
                .await;
            this.update(cx, |model, cx| match result {
                Ok(_) => {
                    cx.open_with_system(std::path::Path::new(&tmp));
                }
                Err(e) => model.toast(&format!("打开失败：{e}"), cx),
            })
            .ok();
        })
        .detach();
    }

    pub fn request_delete_history(&mut self, file: &HistoryFile, cx: &mut Context<Self>) {
        self.set_confirm(
            ConfirmRequest::DeleteHistoryFile {
                path: file.path.clone(),
                name: file.name.clone(),
            },
            cx,
        );
    }

    pub fn delete_history_file(&mut self, path: &str, cx: &mut Context<Self>) {
        match self.registry.history_delete(path) {
            Ok(()) => self.reload_history(cx),
            Err(e) => self.toast(&format!("删除失败：{e}"), cx),
        }
    }

    pub fn request_clear_history(&mut self, cx: &mut Context<Self>) {
        let count = self.history_files.len();
        if count == 0 {
            self.toast("没有可清理的历史文件", cx);
            return;
        }
        self.set_confirm(ConfirmRequest::ClearHistoryFiles { count }, cx);
    }

    pub fn clear_history_files(&mut self, cx: &mut Context<Self>) {
        match self.registry.history_clear() {
            Ok(n) => {
                self.reload_history(cx);
                self.toast(&format!("已删除 {n} 个文件"), cx);
            }
            Err(e) => self.toast(&format!("清空失败：{e}"), cx),
        }
    }

    /// 用系统文件管理器打开日志目录 / 录制目录（留空时用默认目录）。
    pub fn open_dir(&mut self, record: bool, cx: &mut Context<Self>) {
        let target = if record {
            resolve_dir(&self.settings.record_dir, &self.default_dirs.record_dir)
        } else {
            resolve_dir(&self.settings.log_dir, &self.default_dirs.log_dir)
        };
        let Some(path) = target else {
            self.toast("目录不可用", cx);
            return;
        };
        // 目录还没被写过时先建出来，否则资源管理器会停在“找不到位置”
        let _ = std::fs::create_dir_all(&path);
        cx.open_with_system(std::path::Path::new(&path));
    }

    pub fn set_active(&mut self, id: &str, cx: &mut Context<Self>) {
        if self.session(id).is_none() {
            return;
        }
        dlog!(
            "切换会话 -> {id}（面板已存在={}，原会话={}）",
            self.panels.contains_key(id),
            self.active_id
        );
        self.active_id = id.to_string();
        self.page = Page::Session;
        self.capturing = None;
        self.baud_custom = false;
        self.close_preset_form(cx);
        self.sync_timers(cx);
        self.schedule_persist(cx);
        cx.notify();
    }

    pub fn add_session(&mut self, cx: &mut Context<Self>) {
        let name = format!("接口 {}", self.next_session_no);
        self.next_session_no += 1;
        // 新实例从空白配置开始：预设与历史都为空。
        let s = make_session(&name, &[]);
        let id = s.id.clone();
        self.sessions.push(s);
        self.active_id = id;
        self.page = Page::Session;
        self.baud_custom = false;
        self.schedule_persist(cx);
        cx.notify();
    }

    /// 正在被拖动的侧栏会话 id（只有真正产生位移后才算拖动）。
    pub fn dragging_session(&self) -> Option<&str> {
        self.session_drag
            .as_ref()
            .filter(|drag| drag.moved)
            .map(|drag| drag.id.as_str())
    }

    /// 悬浮拖动卡片信息：`(会话 id, 指针 x, 指针 y)`。
    pub fn dragging_card(&self) -> Option<(String, f32, f32)> {
        self.session_drag
            .as_ref()
            .filter(|drag| drag.moved)
            .map(|drag| (drag.id.clone(), drag.pointer_x, drag.pointer_y))
    }

    pub fn session_dragging(&self) -> bool {
        self.session_drag.is_some()
    }

    /// 在会话行上按下左键：记录拖动起点。若未移动就松开，仍然走普通点击逻辑。
    pub fn begin_session_drag(&mut self, id: &str, x: f32, y: f32, cx: &mut Context<Self>) {
        self.suppress_session_click = false;
        let Some(idx) = self.sessions.iter().position(|s| s.id == id) else {
            return;
        };
        if self.sessions.len() <= 1 {
            return;
        }
        self.session_drag = Some(SessionDrag {
            id: id.to_string(),
            start_index: idx,
            start_y: y,
            pointer_x: x,
            pointer_y: y,
            moved: false,
        });
        cx.notify();
    }

    /// 鼠标移动：超过阈值后按行高换算目标位置并实时换位，同时更新悬浮卡片位置。
    /// 返回是否处于拖动中。
    pub fn drag_session_to(&mut self, x: f32, y: f32, cx: &mut Context<Self>) -> bool {
        let Some(drag) = self.session_drag.as_mut() else {
            return false;
        };
        drag.pointer_x = x;
        drag.pointer_y = y;
        let dy = y - drag.start_y;
        if !drag.moved && dy.abs() <= SESSION_DRAG_THRESHOLD {
            return false;
        }
        drag.moved = true;
        let start_index = drag.start_index as isize;
        let id = drag.id.clone();
        let offset = (dy / SESSION_ROW_STEP).round() as isize;
        let target = (start_index + offset).clamp(0, self.sessions.len() as isize - 1) as usize;
        if let Some(current) = self.sessions.iter().position(|s| s.id == id) {
            if current != target {
                let session = self.sessions.remove(current);
                self.sessions.insert(target, session);
                self.schedule_persist(cx);
            }
        }
        // 每次移动都要重绘，悬浮卡片才能跟随指针
        cx.notify();
        true
    }

    /// 松开左键：结束拖动；若真的换过顺序则立即写盘。返回是否发生过移动。
    pub fn end_session_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(drag) = self.session_drag.take() else {
            return false;
        };
        if drag.moved {
            self.suppress_session_click = true;
            self.save_config_now();
        }
        cx.notify();
        drag.moved
    }

    /// 取走并清除「拖动后抑制点击」标记。
    pub fn consume_session_click_suppress(&mut self) -> bool {
        std::mem::take(&mut self.suppress_session_click)
    }

    // ── 右栏条目拖动（预设排序 / 历史拖进预设） ────────────────────────

    /// 按下左键：开始拖动一条预设或历史。
    pub fn begin_item_drag(&mut self, source: DragSource, y: f32, cx: &mut Context<Self>) {
        self.suppress_item_click = false;
        self.item_drag = Some(ItemDrag {
            source,
            start_y: y,
            pointer_y: y,
            moved: false,
            over_preset_card: false,
        });
        cx.notify();
    }

    pub fn item_dragging(&self) -> bool {
        self.item_drag.is_some()
    }

    /// 拖动中：更新指针位置；预设按目标下标实时换位，历史只标记是否悬在预设卡上。
    ///
    /// `target` 是外壳按行 bounds 算出来的落点下标。返回这次移动是否要吞掉事件。
    pub fn drag_item_to(
        &mut self,
        y: f32,
        over_preset_card: bool,
        target: Option<usize>,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(drag) = self.item_drag.as_mut() else {
            return false;
        };
        drag.pointer_y = y;
        if !drag.moved && (y - drag.start_y).abs() <= SESSION_DRAG_THRESHOLD {
            return false;
        }
        drag.moved = true;
        drag.over_preset_card = over_preset_card;
        let source = drag.source.clone();
        if let DragSource::Preset { id } = source {
            if let Some(to) = target {
                let from = self
                    .session(&self.active_id)
                    .and_then(|s| s.presets.iter().position(|p| p.id == id));
                if let Some(from) = from {
                    if from != to {
                        self.reorder_presets(from, to, cx);
                    }
                }
            }
        }
        cx.notify();
        true
    }

    /// 松开左键：结束拖动。历史条目若悬在预设卡上则搬过去。返回是否真的拖动过。
    pub fn end_item_drag(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(drag) = self.item_drag.take() else {
            return false;
        };
        if drag.moved {
            self.suppress_item_click = true;
            if let DragSource::History { key } = &drag.source {
                if drag.over_preset_card {
                    self.move_history_to_preset(key, cx);
                }
            }
        }
        cx.notify();
        drag.moved
    }

    /// 取走并清除「条目拖动后抑制点击」标记。
    pub fn consume_item_click_suppress(&mut self) -> bool {
        std::mem::take(&mut self.suppress_item_click)
    }

    /// 请求关闭会话：无论是否已连接，都先弹确认框。
    pub fn request_close_session(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(s) = self.session(id) else { return };
        let waiting = s.status == ConnStatus::Waiting;
        let open = s.status != ConnStatus::Idle || self.connecting.contains(id);
        self.confirm = Some(ConfirmRequest::CloseSession {
            id: id.to_string(),
            name: Self::display_name(s),
            waiting,
            open,
        });
        cx.notify();
    }

    pub fn close_session(&mut self, id: &str, cx: &mut Context<Self>) {
        self.stop_loops_of(id);
        self.stop_reconnect(id);
        self.user_closed.remove(id);
        self.passive_lost.remove(id);
        if let Some((_, task)) = self.timers.remove(id) {
            drop(task);
        }
        self.recording_paused.remove(id);
        let was_connecting = self.connecting.remove(id);
        let auto_path = if was_connecting {
            self.registry.log_path(id)
        } else {
            None
        };
        // 必须关闭并移除核心会话：否则 TCP 监听套接字 / 数据通道不会释放，
        // 旧会话会变成幽灵服务继续占用端口与连接。
        self.registry.drop_session(id);
        let now = util::now_ms();
        match self.registry.raw_drop_session(id, now) {
            Ok(Some(rec)) => self.materialize_recording(rec, cx),
            Ok(None) => {}
            Err(e) => self.toast(&format!("停止录制失败：{e}"), cx),
        }
        if let Some(path) = auto_path {
            // 连接尚未建立就被关闭：自动日志库只是空壳，一并删掉
            self.registry.raw_remove_file(&path);
        }
        self.panels.remove(id);
        self.sessions.retain(|s| s.id != id);
        if self.active_id == id {
            self.active_id = self
                .sessions
                .first()
                .map(|s| s.id.clone())
                .unwrap_or_default();
            self.baud_custom = false;
        }
        self.sync_timers(cx);
        self.schedule_persist(cx);
        cx.notify();
    }

    /// 就地修改当前会话。
    pub fn patch_active<F>(&mut self, cx: &mut Context<Self>, f: F)
    where
        F: FnOnce(&mut Session),
    {
        let id = self.active_id.clone();
        let Some(s) = self.session_mut(&id) else {
            return;
        };
        f(s);
        self.after_session_edit(&id, cx);
        cx.notify();
    }

    pub fn patch_session<F>(&mut self, id: &str, cx: &mut Context<Self>, f: F)
    where
        F: FnOnce(&mut Session),
    {
        let Some(s) = self.session_mut(id) else {
            return;
        };
        f(s);
        self.after_session_edit(id, cx);
        cx.notify();
    }

    /// 会话参数改动后：按需重建定时任务、落盘。
    fn after_session_edit(&mut self, id: &str, cx: &mut Context<Self>) {
        let _ = id;
        self.sync_timers(cx);
        self.schedule_persist(cx);
    }

    /// 当前会话是否正在进行连接 / 已连接 / 监听中（此时连接参数不可修改）。
    fn conn_params_locked(&self, id: &str) -> bool {
        self.connecting.contains(id)
            || self
                .session(id)
                .map(|s| s.status != ConnStatus::Idle)
                .unwrap_or(false)
    }

    pub fn set_tab(&mut self, tab: Tab, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        if self.conn_params_locked(&id) {
            return;
        }
        self.patch_active(cx, |s| s.tab = tab);
        // 网络页要列本机地址：切过去时刷一次（网卡状态可能变了）
        if tab == Tab::Net {
            self.refresh_local_ips(cx);
        }
    }

    /// 刷新本机网卡地址缓存（「本地 IP」下拉的候选）。
    pub fn refresh_local_ips(&mut self, cx: &mut Context<Self>) {
        let ips = serialtools_core::local_ips();
        if ips == self.local_ips {
            return;
        }
        self.local_ips = ips;
        cx.notify();
    }

    /// 切换波特率是走下拉还是自定义输入（铅笔按钮）。
    ///
    /// 只是界面的输入方式，不落盘：切会话时复位为下拉。
    pub fn set_baud_custom(&mut self, value: bool, cx: &mut Context<Self>) {
        if self.baud_custom == value {
            return;
        }
        self.baud_custom = value;
        cx.notify();
    }

    pub fn patch_serial<F>(&mut self, cx: &mut Context<Self>, f: F)
    where
        F: FnOnce(&mut SerialParams),
    {
        let id = self.active_id.clone();
        if self.conn_params_locked(&id) {
            return;
        }
        self.patch_active(cx, |s| f(&mut s.params.serial));
    }

    pub fn patch_net<F>(&mut self, cx: &mut Context<Self>, f: F)
    where
        F: FnOnce(&mut NetParams),
    {
        let id = self.active_id.clone();
        if self.conn_params_locked(&id) {
            return;
        }
        self.patch_active(cx, |s| f(&mut s.params.net));
    }

    pub fn patch_recv<F>(&mut self, cx: &mut Context<Self>, f: F)
    where
        F: FnOnce(&mut RecvOptions),
    {
        let id = self.active_id.clone();
        let before = self.session(&id).map(|s| s.recv.clone());
        self.patch_active(cx, |s| f(&mut s.recv));
        let after = self.session(&id).map(|s| s.recv.clone());
        if let (Some(before), Some(after)) = (before, after) {
            if before != after {
                // 断帧规则 / 编码变化：core 会先把残余字节按旧规则收成一帧
                self.registry.set_recv_options(&id, after.clone());
                // 界面同步：hex / 时间戳 / 自动换行都从这里生效
                let panel = self.panel_for(&id, cx);
                panel.update(cx, |panel, cx| panel.set_recv_options(&after, cx));
            }
        }
    }

    pub fn patch_send<F>(&mut self, cx: &mut Context<Self>, f: F)
    where
        F: FnOnce(&mut SendOptions),
    {
        self.patch_active(cx, |s| f(&mut s.send));
    }

    pub fn set_draft(&mut self, text: String, cx: &mut Context<Self>) {
        self.patch_active(cx, |s| s.draft = text);
    }

    /// 分栏尺寸变化后写回设置并落盘（拖动松手、折叠切换时调用）。
    #[allow(clippy::too_many_arguments)]
    pub fn set_layout(
        &mut self,
        side_w: f32,
        left_w: f32,
        right_w: f32,
        side_collapsed: bool,
        right_collapsed: bool,
        preset_ratio: f32,
        send_height: f32,
        cx: &mut Context<Self>,
    ) {
        {
            let s = &mut self.settings;
            s.side_w = side_w;
            s.left_w = left_w;
            s.right_w = right_w;
            s.side_collapsed = side_collapsed;
            s.right_collapsed = right_collapsed;
            s.preset_ratio = preset_ratio;
            s.send_height = send_height;
        }
        self.schedule_persist(cx);
        cx.notify();
    }

    /// Esc 取消重命名：丢弃输入框内容，不写回 customName。
    pub fn cancel_renaming(&mut self, cx: &mut Context<Self>) {
        if cancel_rename_state(&mut self.renaming) {
            cx.notify();
        }
    }

    /// 重命名会话；空输入表示回到自动标签。
    pub fn rename_session(&mut self, id: &str, name: &str, cx: &mut Context<Self>) {
        let name = name.trim().to_string();
        self.patch_session(id, cx, |s| {
            s.custom_name = if name.is_empty() { None } else { Some(name) };
        });
        if self.renaming.as_deref() == Some(id) {
            self.renaming = None;
        }
    }

    /// 记录重命名输入框内的鼠标按下。
    ///
    /// 用来区分「点击输入框外面」（要提交改名）与「从框内拖选文本到外面松手」
    /// （不算点击外面，不提交）。
    pub fn rename_press_inside(&mut self) {
        self.rename_press.press_inside();
    }

    /// 记录鼠标按下发生在输入框外（清掉可能残留的标记）。
    pub fn rename_press_outside(&mut self) {
        self.rename_press.press_outside();
    }

    /// 记录在输入框内松开左键。
    pub fn rename_release_inside(&mut self) {
        self.rename_press.release_inside();
    }

    /// 在框外松开左键：返回 `true` 表示是「框内拖选文本到外面松手」，不该提交改名。
    pub fn take_rename_pressed_inside(&mut self) -> bool {
        self.rename_press.take_outside_release()
    }

    // ── 串口枚举 ────────────────────────────────────────────────────────

    pub fn refresh_ports(&mut self, cx: &mut Context<Self>) {
        match Registry::list_ports() {
            Ok(list) => {
                apply_first_serial_port(&mut self.sessions, &list);
                self.ports = list;
            }
            Err(e) => {
                self.toast(&format!("枚举串口失败：{e}"), cx);
            }
        }
        cx.notify();
    }

    // ── 连接 ────────────────────────────────────────────────────────────

    pub fn connect(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        self.connect_id(&id, false, cx);
    }

    /// 打开指定会话的连接。`quiet` 为真时不弹 toast、失败也不写系统日志
    /// （自动重连的每一次失败都写一行，无人值守时会把日志刷爆）。
    pub fn connect_id(&mut self, id: &str, quiet: bool, cx: &mut Context<Self>) {
        // 用户明确要连接：清掉「主动关闭」标记，被动断开后允许自动重连。
        self.user_closed.remove(id);
        if !quiet {
            // 手动连接是一次新的意图：之前「被动断开过」的记录作废。
            self.passive_lost.remove(id);
        }
        let id = id.to_string();
        let Some(s) = self.session(&id).cloned() else {
            return;
        };
        if s.status != ConnStatus::Idle || self.connecting.contains(&id) {
            return;
        }
        // 串口为空是本地校验，直接提示，不必进后台任务
        if s.tab == Tab::Serial && s.params.serial.port.trim().is_empty() {
            if !quiet {
                self.push_sys(&id, "打开失败：请先选择串口".into(), cx);
                self.toast("请先选择串口", cx);
            }
            return;
        }
        // 网络参数能本地判定的错误（IP 格式、必填地址等）立即提示，不进入「连接中…」
        if s.tab == Tab::Net {
            if let Err(e) = s.params.net.validate() {
                if !quiet {
                    self.push_sys(&id, format!("打开失败：{e}"), cx);
                    self.toast(&e, cx);
                }
                return;
            }
        }
        // 自动原始日志库必须在第一条读取批次之前打开
        let stamp = util::now_stamp();
        let session_name = AppModel::display_name(&s);
        if let Err(e) = self
            .registry
            .raw_open_auto(&id, &session_name, &stamp, util::now_ms())
        {
            eprintln!("[serialtools] 创建自动日志库失败：{e}");
        }

        let panel = self.panel_for(&id, cx);
        let notifier = self.notifier(&id, &panel, cx);
        // 恢复的会话配置必须在第一个读批次前生效（core 默认值只用于新会话）。
        self.registry.set_recv_options(&id, s.recv.clone());

        self.connecting.insert(id.clone());
        let registry = self.registry.clone();
        let sid = id.clone();
        let tab = s.tab;
        let serial = s.params.serial.clone();
        let net = s.params.net.clone();
        let sid_bg = sid.clone();
        // 打开串口 / TCP 连接 / DNS 解析可能阻塞数秒，放到后台线程，避免冻结界面。
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    if tab == Tab::Serial {
                        registry.open_serial(&sid_bg, &serial, notifier)
                    } else {
                        registry.open_net(&sid_bg, &net, notifier)
                    }
                })
                .await;
            this.update(cx, |model, cx| {
                let still_wanted = model.connecting.remove(&sid);
                if !still_wanted || model.session(&sid).is_none() {
                    // 连接过程中会话已被关闭/断开：收掉可能刚建立的核心会话与空日志库。
                    model.registry.drop_session(&sid);
                    model.registry.raw_discard_auto(&sid, util::now_ms());
                    cx.notify();
                    return;
                }
                match result {
                    Ok(info) => {
                        model.passive_lost.remove(&sid);
                        model.patch_session(&sid, cx, |s| {
                            s.status = if info.waiting {
                                ConnStatus::Waiting
                            } else {
                                ConnStatus::Connected
                            };
                            s.label = info.label.clone();
                        });
                        let local = info
                            .local
                            .as_deref()
                            .map(|l| format!("（本地 {l}）"))
                            .unwrap_or_default();
                        let prefix = if quiet {
                            "已自动重连："
                        } else {
                            "已打开："
                        };
                        model.push_sys(&sid, format!("{prefix}{}{local}", info.label), cx);
                    }
                    Err(e) => {
                        // 打开失败不应在历史页留下空的自动日志库
                        model.registry.raw_discard_auto(&sid, util::now_ms());
                        if !quiet {
                            model.push_sys(&sid, format!("打开失败：{e}"), cx);
                            model.toast(&e, cx);
                        }
                    }
                }
                model.sync_timers(cx);
                model.sync_reconnects(cx);
                cx.notify();
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    pub fn disconnect(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        self.disconnect_id(&id, cx);
    }

    /// 关闭指定会话的连接（用户主动操作：不触发自动重连）。
    pub fn disconnect_id(&mut self, id: &str, cx: &mut Context<Self>) {
        // 若还在后台打开连接，取消“想要连接”的标记，后台完成时会自行收尾。
        self.connecting.remove(id);
        self.user_closed.insert(id.to_string());
        self.passive_lost.remove(id);
        self.stop_reconnect(id);
        self.stop_loops_of(id);
        self.registry.close(id);
        self.patch_session(id, cx, |s| {
            s.status = ConnStatus::Idle;
            s.label.clear();
            s.send.timer = false;
        });
        self.push_sys(id, "已关闭连接".to_string(), cx);
        self.registry.raw_close_auto(id, util::now_ms());
        self.sync_timers(cx);
        cx.notify();
    }

    fn notifier(&self, sid: &str, panel: &Entity<LogPanel>, cx: &App) -> Notifier {
        let inbox = panel.read(cx).inbox();
        let registry = self.registry.clone();
        let status = self.status_tx.clone();
        let _sid = sid.to_string();
        Arc::new(move |ev: CoreEvent| match ev {
            CoreEvent::Rx(batch) => {
                // 原始字节先落到 SQLite 原始日志库，再交给界面（界面只是显示/裁剪）
                if !batch.raw.is_empty() {
                    let _ = registry.raw_append(&batch.session, &batch.raw);
                }
                inbox.push(&batch.session, batch.lines, batch.bytes);
            }
            // 状态面低频，走通道回 UI 线程
            other => {
                let _ = status.send_blocking(other);
            }
        })
    }

    fn apply_core_event(&mut self, ev: CoreEvent, cx: &mut Context<Self>) {
        // 会话已被关闭后仍可能有迟到的 Opened/Waiting/Closed 事件：
        // 直接忽略，否则 push_sys/panel_for 会为已删除的会话重建面板和核心状态。
        let stale = match &ev {
            CoreEvent::Opened { session, .. }
            | CoreEvent::Waiting { session, .. }
            | CoreEvent::Closed { session, .. } => self.session(session).is_none(),
            CoreEvent::Rx(_) => false,
        };
        if stale {
            return;
        }
        match ev {
            CoreEvent::Rx(_) => {}
            CoreEvent::Opened { session, info } => {
                self.patch_session(&session, cx, |s| {
                    s.status = ConnStatus::Connected;
                    s.label = info.label.clone();
                });
                self.push_sys(&session, format!("已连接：{}", info.label), cx);
            }
            CoreEvent::Waiting { session, info } => {
                // 回到监听中意味着当前数据通道已断开：循环/定时发送必须一并停止，
                // 否则任务退出后界面仍显示“循环中/定时发送”，重连后状态也会错乱。
                self.stop_loops_of(&session);
                self.patch_session(&session, cx, |s| {
                    s.status = ConnStatus::Waiting;
                    s.label = info.label.clone();
                    s.send.timer = false;
                });
                self.push_sys(
                    &session,
                    format!("客户端已断开，回到监听中：{}", info.label),
                    cx,
                );
                self.sync_timers(cx);
            }
            CoreEvent::Closed { session, reason } => {
                self.stop_loops_of(&session);
                self.patch_session(&session, cx, |s| {
                    s.status = ConnStatus::Idle;
                    s.label.clear();
                    s.send.timer = false;
                });
                self.push_sys(&session, format!("连接已关闭：{reason}"), cx);
                self.registry.raw_close_auto(&session, util::now_ms());
                self.sync_timers(cx);
                // 被动断开：记下来，开了「自动重连」就按间隔继续尝试
                self.passive_lost.insert(session.clone());
                self.sync_reconnects(cx);
            }
        }
        cx.notify();
    }

    // ── 日志面板与行 ────────────────────────────────────────────────────

    /// 取（必要时创建）某会话的日志面板。
    pub fn panel_for(&mut self, id: &str, cx: &mut Context<Self>) -> Entity<LogPanel> {
        if let Some(panel) = self.panels.get(id) {
            let panel = panel.clone();
            if let Some(recv) = self.session(id).map(|s| s.recv.clone()) {
                panel.update(cx, |panel, cx| panel.set_recv_options(&recv, cx));
            }
            return panel;
        }
        let settings = self.settings.clone();
        let tz = self.tz_min;
        let model_entity = cx.entity();
        let panel = cx.new(|cx| {
            let mut panel = LogPanel::with_settings(settings, cx);
            panel.set_tz_offset_minutes(tz);
            panel.attach(model_entity, cx);
            panel
        });
        dlog!("创建日志面板 {id}");
        panel.update(cx, |panel, _| panel.set_session(Some(id.to_string())));
        if let Some(recv) = self.session(id).map(|s| s.recv.clone()) {
            panel.update(cx, |panel, cx| panel.set_recv_options(&recv, cx));
        }
        self.panels.insert(id.to_string(), panel.clone());
        panel
    }

    /// 追加本地生成的行（TX / SYS），同时写入原始日志库。
    pub fn append_local(
        &mut self,
        sid: &str,
        lines: Vec<serialtools_core::types::LogLine>,
        raw: Vec<RawRecord>,
        cx: &mut Context<Self>,
    ) {
        if raw.is_empty() && lines.is_empty() {
            return;
        }
        if raw.is_empty() {
            self.registry.note_local_line(sid);
        } else if let Err(e) = self.registry.log_local_raw(sid, &raw) {
            eprintln!("[serialtools] 追加原始日志失败：{e}");
        }
        if lines.is_empty() {
            return;
        }
        let panel = self.panel_for(sid, cx);
        panel.read(cx).push_batch(RxBatch {
            session: sid.to_string(),
            lines,
            bytes: 0,
            raw: Vec::new(),
        });
    }

    pub fn push_sys(&mut self, sid: &str, text: String, cx: &mut Context<Self>) {
        let ts = util::now_ms();
        let raw = RawRecord::sys(ts, &text);
        let line = serialtools_core::types::LogLine {
            id: next_line_id(),
            dir: serialtools_core::LineDir::Sys,
            ts,
            text,
            hex_text: String::new(),
            eol: None,
        };
        self.append_local(sid, vec![line], vec![raw], cx);
    }

    pub fn clear_log(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        // core 清队列与外壳清收件箱必须在同一个 RX 顺序临界区内完成：
        // notifier 也在该锁内投递，因此不会有旧批次落在两次清理之间。
        let panel = self.panels.get(&id).cloned();
        let sessions = &mut self.sessions;
        let active_id = id.clone();
        self.registry.clear_then(&id, || {
            if let Some(panel) = panel {
                panel.update(cx, |panel, cx| panel.clear(cx));
            }
            if let Some(s) = sessions.iter_mut().find(|s| s.id == active_id) {
                s.rx = 0;
                s.tx = 0;
            }
        });
        cx.notify();
    }

    /// 暂停 / 继续显示。暂停只是停止界面显示，原始数据照常记录；
    /// 恢复后不补发暂停期间的数据。切换时写一条 SYS 行（同时落原始库），
    /// 便于在界面和导出日志里看出何时暂停过。
    pub fn toggle_pause(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        let Some(paused) = self.session(&id).map(|s| s.recv.paused) else {
            return;
        };
        let next = !paused;
        self.patch_session(&id, cx, |s| s.recv.paused = next);
        self.registry.set_paused(&id, next);
        if let Some(panel) = self.panels.get(&id).cloned() {
            panel.update(cx, |panel, cx| panel.set_paused(next, cx));
        }
        let text = if next {
            "已暂停显示（原始数据继续记录）"
        } else {
            "已恢复显示"
        };
        self.push_sys(&id, text.to_string(), cx);
        cx.notify();
    }

    // ── 发送 / 循环 / 定时 ──────────────────────────────────────────────

    pub fn send_draft(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        self.send_draft_for(&id, cx);
    }

    /// 发送指定会话的草稿（后台定时发送必须用它，不能用当前激活会话）。
    pub fn send_draft_for(&mut self, sid: &str, cx: &mut Context<Self>) {
        let Some(s) = self.session(sid).cloned() else {
            return;
        };
        if s.draft.trim().is_empty() {
            if sid == self.active_id {
                self.toast("发送内容为空", cx);
            }
            return;
        }
        let item = SendItem {
            name: None,
            text: s.draft.clone(),
            hex: s.send.hex,
            eol: s.send.eol.clone(),
            // 发送框草稿用发送卡当前的设置
            use_recv_encoding: s.send.use_recv_encoding,
            encoding: s.send.encoding.clone(),
            newline: s.send.newline.clone(),
            loop_ms: s.send.loop_ms,
        };
        self.send_item(sid, &item, cx);
    }

    /// 发送一条内容。编码 / HEX 解析失败、未连接、上一次未完成都在这里拦下。
    pub fn send_item(&mut self, sid: &str, item: &SendItem, cx: &mut Context<Self>) {
        let Some(s) = self.session(sid).cloned() else {
            return;
        };
        match s.status {
            ConnStatus::Idle => {
                self.push_sys(sid, "尚未建立连接".into(), cx);
                return;
            }
            ConnStatus::Waiting => {
                self.push_sys(sid, "尚未有客户端接入".into(), cx);
                return;
            }
            ConnStatus::Connected => {}
        }
        if self.sending.contains(sid) {
            self.push_sys(sid, "上一次发送尚未完成".into(), cx);
            return;
        }
        let eol = util::eol_text(&item.eol);
        // 发送设置随条目走：编码、换行符都用条目自己的（草稿条目来自发送卡）
        let enc = if item.use_recv_encoding {
            &s.recv.encoding
        } else {
            &item.encoding
        };
        let payload = match if item.hex {
            util::parse_hex(&item.text)
        } else {
            // 文本里的换行按条目的「换行符」统一转换后再编码
            let text = util::apply_newline(&item.text, &item.newline);
            Registry::encode_text(&text, enc)
        } {
            Ok(bytes) => bytes,
            Err(e) => {
                self.push_sys(sid, format!("发送内容有误：{e}"), cx);
                return;
            }
        };
        let mut bytes = payload.clone();
        bytes.extend_from_slice(eol.as_bytes());
        if bytes.is_empty() {
            self.push_sys(sid, "没有可发送的内容".into(), cx);
            return;
        }
        let shown = if item.hex {
            util::to_hex(&payload)
        } else {
            item.text.clone()
        };
        self.dispatch_send(
            sid.to_string(),
            bytes,
            shown,
            util::to_hex(&payload),
            item.eol.clone(),
            item.clone(),
            cx,
        );
    }

    fn dispatch_send(
        &mut self,
        sid: String,
        bytes: Vec<u8>,
        shown: String,
        hex_text: String,
        eol: String,
        item: SendItem,
        cx: &mut Context<Self>,
    ) {
        self.sending.insert(sid.clone());
        let registry = self.registry.clone();
        let send_sid = sid.clone();
        let raw_bytes = bytes.clone();
        cx.spawn(async move |this, cx| {
            let len = bytes.len();
            let result = cx
                .background_executor()
                .spawn({
                    let registry = registry.clone();
                    let send_sid = send_sid.clone();
                    async move { registry.send(&send_sid, &bytes) }
                })
                .await;
            this.update(cx, |model, cx| {
                model.finish_send(sid, result, len, shown, hex_text, eol, item, raw_bytes, cx)
            })
            .ok();
        })
        .detach();
        cx.notify();
    }

    #[allow(clippy::too_many_arguments)]
    fn finish_send(
        &mut self,
        sid: String,
        result: Result<usize, String>,
        len: usize,
        shown: String,
        hex_text: String,
        eol: String,
        item: SendItem,
        raw_bytes: Vec<u8>,
        cx: &mut Context<Self>,
    ) {
        self.sending.remove(&sid);
        match result {
            Ok(_) => {
                let ts = util::now_ms();
                let line = serialtools_core::types::LogLine {
                    id: next_line_id(),
                    dir: serialtools_core::LineDir::Tx,
                    ts,
                    text: shown,
                    hex_text,
                    eol: if eol.is_empty() { None } else { Some(eol) },
                };
                let raw = RawRecord::new(ts, RecordKind::Tx, raw_bytes);
                self.append_local(&sid, vec![line], vec![raw], cx);
                if let Some(s) = self.session_mut(&sid) {
                    s.tx += len as u64;
                    record_history(s, &item);
                }
            }
            Err(e) => {
                self.push_sys(&sid, format!("发送失败：{e}"), cx);
            }
        }
        cx.notify();
    }

    pub fn toggle_loop(&mut self, sid: &str, item: &SendItem, cx: &mut Context<Self>) {
        let key = loop_key(sid, item);
        if self.loops.remove(&key).is_some() {
            cx.notify();
            return;
        }
        let Some(s) = self.session(sid) else { return };
        if s.status == ConnStatus::Idle {
            self.push_sys(sid, "尚未建立连接，循环未启动".into(), cx);
            return;
        }
        // 循环间隔随条目走（草稿条目来自发送卡的「间隔」）
        let interval = item.loop_ms.max(10) as u64;
        let sid_s = sid.to_string();
        let item = item.clone();
        let key_c = key.clone();
        let task = cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(interval))
                .await;
            let keep = this
                .update(cx, |model, cx| {
                    let connected = model
                        .session(&sid_s)
                        .map(|s| s.status == ConnStatus::Connected)
                        .unwrap_or(false);
                    if connected {
                        model.send_item(&sid_s, &item, cx);
                    } else {
                        // 连接断开时自行清理循环键，避免残留“循环中”状态。
                        model.loops.remove(&key_c);
                    }
                    connected
                })
                .unwrap_or(false);
            if !keep {
                break;
            }
        });
        self.loops.insert(key, task);
        cx.notify();
    }

    fn stop_loops_of(&mut self, sid: &str) {
        let prefix = format!("{sid}|");
        let keys: Vec<String> = self
            .loops
            .keys()
            .filter(|k| k.starts_with(&prefix))
            .cloned()
            .collect();
        for key in keys {
            self.loops.remove(&key);
        }
    }

    /// 停止当前会话的循环 / 定时发送（Esc）。
    pub fn stop_loops(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        self.stop_loops_of(&id);
        if let Some((_, task)) = self.timers.remove(&id) {
            drop(task);
        }
        self.patch_session(&id, cx, |s| s.send.timer = false);
        self.toast("已停止循环 / 定时发送", cx);
        cx.notify();
    }

    /// 按会话状态与「定时发送」开关同步定时任务。
    pub fn sync_timers(&mut self, cx: &mut Context<Self>) {
        let sessions: Vec<(String, bool, u64)> = self
            .sessions
            .iter()
            .map(|s| {
                (
                    s.id.clone(),
                    s.send.timer && s.status == ConnStatus::Connected,
                    s.send.loop_ms.max(10) as u64,
                )
            })
            .collect();

        for (sid, want, ms) in &sessions {
            let current = self.timers.get(sid).map(|(m, _)| *m);
            if *want && current != Some(*ms) {
                self.timers.remove(sid);
                let sid_c = sid.clone();
                let interval = *ms;
                let task = cx.spawn(async move |this, cx| loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(interval))
                        .await;
                    let keep = this
                        .update(cx, |model, cx| {
                            let (connected, timer) = match model.session(&sid_c) {
                                Some(s) => (s.status == ConnStatus::Connected, s.send.timer),
                                None => (false, false),
                            };
                            if connected && timer {
                                model.send_draft_for(&sid_c, cx);
                            }
                            connected && timer
                        })
                        .unwrap_or(false);
                    if !keep {
                        break;
                    }
                });
                self.timers.insert(sid.clone(), (*ms, task));
            } else if !*want && current.is_some() {
                self.timers.remove(sid);
            }
        }

        let known: Vec<String> = sessions.iter().map(|(sid, _, _)| sid.clone()).collect();
        self.timers.retain(|sid, _| known.contains(sid));
    }

    // ── 自动重连 ────────────────────────────────────────────────────────

    /// 该会话现在是否应该重连：开了开关、是被动断开的、且仍未连上。
    ///
    /// 只覆盖串口与 TCP 客户端：TCP 服务端断开后本来就在监听，UDP 没有「连接」可重连。
    fn wants_reconnect(&self, s: &Session) -> bool {
        if !s.send.auto_reconnect
            || s.status != ConnStatus::Idle
            || self.user_closed.contains(&s.id)
            || !self.passive_lost.contains(&s.id)
        {
            return false;
        }
        match s.tab {
            Tab::Serial => true,
            Tab::Net => s.params.net.mode == NetMode::TcpClient,
        }
    }

    /// 停掉某个会话的重连任务。
    pub fn stop_reconnect(&mut self, id: &str) {
        self.reconnects.remove(id);
    }

    /// 按会话状态同步自动重连任务（结构与 [`Self::sync_timers`] 一致）。
    pub fn sync_reconnects(&mut self, cx: &mut Context<Self>) {
        let sessions: Vec<(String, bool, u64)> = self
            .sessions
            .iter()
            .map(|s| {
                (
                    s.id.clone(),
                    self.wants_reconnect(s),
                    s.send.reconnect_ms.max(100) as u64,
                )
            })
            .collect();

        for (sid, want, ms) in &sessions {
            let current = self.reconnects.get(sid).map(|(m, _)| *m);
            if *want && current != Some(*ms) {
                self.reconnects.remove(sid);
                let sid_c = sid.clone();
                let interval = *ms;
                let task = cx.spawn(async move |this, cx| loop {
                    cx.background_executor()
                        .timer(Duration::from_millis(interval))
                        .await;
                    let keep = this
                        .update(cx, |model, cx| {
                            let Some(s) = model.session(&sid_c).cloned() else {
                                return false;
                            };
                            if !model.wants_reconnect(&s) {
                                return false;
                            }
                            // 上一次尝试还在后台进行：这一轮跳过，等下一次
                            if model.connecting.contains(&sid_c) {
                                return true;
                            }
                            model.connect_id(&sid_c, true, cx);
                            true
                        })
                        .unwrap_or(false);
                    if !keep {
                        break;
                    }
                });
                self.reconnects.insert(sid.clone(), (*ms, task));
            } else if !*want && current.is_some() {
                self.reconnects.remove(sid);
            }
        }

        let known: Vec<String> = sessions.iter().map(|(sid, _, _)| sid.clone()).collect();
        self.reconnects.retain(|sid, _| known.contains(sid));
    }

    // ── 录制 ────────────────────────────────────────────────────────────

    pub fn toggle_record(&mut self, direct: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.toggle_record_ui(direct, cx);
        window.prevent_default();
        cx.notify();
    }

    /// 开始 / 停止录制（不涉及窗口，供面板按钮在 `App::defer` 里调用）。
    pub fn toggle_record_ui(&mut self, direct: bool, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        let Some(s) = self.session(&id).cloned() else {
            return;
        };
        if s.rec_path.is_some() {
            self.recording_paused.remove(&id);
            match self.registry.raw_record_stop(&id, util::now_ms()) {
                Ok(Some(rec)) => {
                    self.patch_session(&id, cx, |s| s.rec_path = None);
                    self.toast("录制已停止，正在生成录制文件…", cx);
                    self.materialize_recording(rec, cx);
                }
                Ok(None) => {
                    self.patch_session(&id, cx, |s| s.rec_path = None);
                    self.toast("录制已停止", cx);
                }
                Err(e) => self.toast(&format!("停止录制失败：{e}"), cx),
            }
            return;
        }
        let stamp = util::now_stamp();
        let session_name = AppModel::display_name(&s);
        if direct {
            match self
                .registry
                .raw_record_start(&id, &session_name, &stamp, None, util::now_ms())
            {
                Ok(path) => {
                    self.recording_paused.remove(&id);
                    self.patch_session(&id, cx, |s| s.rec_path = Some(path.clone()));
                    self.toast(&format!("录制中：{path}"), cx);
                }
                Err(e) => self.toast(&format!("录制失败：{e}"), cx),
            }
            return;
        }
        // 非直存：先让用户选保存位置
        let dir = std::path::PathBuf::from(&self.default_dirs.record_dir);
        let name = format!("record-{}.db", stamp.replace([':', ' '], "-"));
        let rx = cx.prompt_for_new_path(&dir, Some(&name));
        let registry = self.registry.clone();
        cx.spawn(async move |this, cx| {
            let picked = match rx.await {
                Ok(Ok(Some(path))) => Some(path.to_string_lossy().into_owned()),
                _ => None,
            };
            let Some(path) = picked else { return };
            let result = registry.raw_record_start(
                &id,
                &session_name,
                &util::now_stamp(),
                Some(&path),
                util::now_ms(),
            );
            this.update(cx, |model, cx| match result {
                Ok(path) => {
                    model.recording_paused.remove(&id);
                    model.patch_session(&id, cx, |s| s.rec_path = Some(path.clone()));
                    model.toast(&format!("录制中：{path}"), cx);
                }
                Err(e) => model.toast(&format!("录制失败：{e}"), cx),
            })
            .ok();
        })
        .detach();
    }

    /// 当前会话是否处于「暂停录制」状态。
    pub fn is_recording_paused(&self, sid: &str) -> bool {
        self.recording_paused.contains(sid)
    }

    /// 暂停 / 继续录制（只更新录制区间，不双写数据）。
    pub fn toggle_record_pause(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        let recording = self
            .session(&id)
            .map(|s| s.rec_path.is_some())
            .unwrap_or(false);
        if !recording {
            return;
        }
        let paused = self.recording_paused.contains(&id);
        let now = util::now_ms();
        if paused {
            match self.registry.raw_record_resume(&id, now) {
                Ok(_) => {
                    self.recording_paused.remove(&id);
                    self.toast("录制继续", cx);
                }
                Err(e) => self.toast(&format!("继续录制失败：{e}"), cx),
            }
        } else {
            match self.registry.raw_record_pause(&id, now) {
                Ok(_) => {
                    self.recording_paused.insert(id.clone());
                    self.toast("录制已暂停", cx);
                }
                Err(e) => self.toast(&format!("暂停录制失败：{e}"), cx),
            }
        }
        cx.notify();
    }

    /// 停止后把录制库在后台物化（按区间从自动日志库补帧），完成后提示。
    fn materialize_recording(&mut self, rec: RecordingDb, cx: &mut Context<Self>) {
        let path = rec.path().to_string_lossy().into_owned();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move {
                    let mut rec = rec;
                    rec.materialize()
                })
                .await;
            this.update(cx, |model, cx| match result {
                Ok(n) => model.toast(&format!("录制已保存：{path}（{n} 条）"), cx),
                Err(e) => model.toast(&format!("录制保存失败：{e}"), cx),
            })
            .ok();
        })
        .detach();
    }

    // ── 日志导出 / 打开 ──────────────────────────────────────────────────

    /// 打开记录文件：把当前会话的自动日志按默认选项导出为临时文本后打开。
    pub fn reveal_log(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        let encoding = self
            .session(&id)
            .map(|s| s.recv.encoding.clone())
            .unwrap_or_else(|| "utf-8".into());
        self.registry.raw_flush(&id);
        match self.registry.log_path(&id) {
            Some(path) => self.open_raw_as_text(path, "preview", &encoding, cx),
            None => self.toast("还没有自动记录的日志文件", cx),
        }
    }

    /// 打开导出选项对话框（当前会话自动日志）。
    pub fn export_log(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        let Some(s) = self.session(&id) else { return };
        let label = AppModel::display_name(s);
        let encoding = if s.recv.encoding.trim().is_empty() {
            "utf-8".to_string()
        } else {
            s.recv.encoding.clone()
        };
        self.export_dialog = Some(ExportDialogState {
            target: ExportTarget::Auto { sid: id },
            default_name: export_file_name(&label),
            start_dir: self.default_dirs.log_dir.clone(),
            format_hex: false,
            encoding,
            with_ts: true,
            with_kind: true,
            include_sys: true,
        });
        cx.notify();
    }

    /// 从历史页对某个原始日志库打开导出选项对话框。
    pub fn request_export_file(&mut self, path: &str, name: &str, cx: &mut Context<Self>) {
        let stem = std::path::Path::new(name)
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_else(|| "log".into());
        let start_dir = std::path::Path::new(path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| self.default_dirs.log_dir.clone());
        self.export_dialog = Some(ExportDialogState {
            target: ExportTarget::File {
                path: path.to_string(),
            },
            default_name: format!("{stem}.log"),
            start_dir,
            format_hex: false,
            encoding: "utf-8".into(),
            with_ts: true,
            with_kind: true,
            include_sys: true,
        });
        cx.notify();
    }

    pub fn close_export_dialog(&mut self, cx: &mut Context<Self>) {
        self.export_dialog = None;
        cx.notify();
    }

    /// 打开「自定义断帧」配置弹窗（起始 / 结束标记、边界字节）。
    pub fn open_custom_framing(&mut self, cx: &mut Context<Self>) {
        self.custom_framing_open = true;
        cx.notify();
    }

    /// 关闭「自定义断帧」配置弹窗。
    pub fn close_custom_framing(&mut self, cx: &mut Context<Self>) {
        self.custom_framing_open = false;
        cx.notify();
    }

    // ── 在线更新（状态机在 Core / UpdateKit；这里只做线程桥与持久化） ──

    fn sync_update_prefs(&mut self, cx: &mut Context<Self>) {
        if self.updater.take_prefs_dirty() {
            let prefs = self.updater.prefs().clone();
            update::apply_prefs_to_settings(&mut self.settings, &prefs);
            self.schedule_persist(cx);
        }
    }

    pub fn update_phase(&self) -> &UpdatePhase {
        self.updater.phase()
    }

    pub fn update_open(&self) -> bool {
        self.updater.dialog_open()
    }

    pub fn update_cancelling(&self) -> bool {
        self.updater.cancelling()
    }

    /// 启动时初始化：先恢复已校验缓存；否则按偏好自动检查一次。
    pub fn auto_check_update(&mut self, cx: &mut Context<Self>) {
        let cached = update::restore_cached_update(ShellVariant::Gpui, update::CURRENT_VERSION);
        if let Some(req) = self.updater.bootstrap(cached, update::CURRENT_VERSION) {
            self.launch_update_check(req, cx);
        }
        self.sync_update_prefs(cx);
        cx.notify();
    }

    /// 标题栏更新按钮：打开更新中心；由状态机决定是否自动重查。
    pub fn request_update(&mut self, cx: &mut Context<Self>) {
        let req = self.updater.open(util::now_ms() as i64);
        dlog!(
            "update: open phase={} recheck={}",
            self.updater.phase().name(),
            req.is_some()
        );
        if let Some(req) = req {
            self.launch_update_check(req, cx);
        }
        cx.notify();
    }

    fn launch_update_check(&mut self, req: update::CheckRequest, cx: &mut Context<Self>) {
        dlog!("update: spawn check token={} source={}", req.token, req.source.id());
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { update::check_update(ShellVariant::Gpui, req.source) })
                .await;
            dlog!("update: check done token={} ok={}", req.token, result.is_ok());
            this.update(cx, |model, cx| {
                let cached = if result.as_ref().is_ok_and(|i| i.available) {
                    update::restore_cached_update(ShellVariant::Gpui, update::CURRENT_VERSION)
                } else {
                    None
                };
                let was_open = model.updater.dialog_open();
                model.updater.on_check_finished(
                    req.token,
                    util::now_ms() as i64,
                    result,
                    cached,
                    update::CURRENT_VERSION,
                );
                model.sync_update_prefs(cx);
                let toast_msg = if !was_open {
                    match model.updater.phase() {
                        UpdatePhase::Available(info) => {
                            Some(format!("发现新版本 v{}", info.latest))
                        }
                        UpdatePhase::Ready { info, .. } => {
                            Some(format!("新版本 v{} 已就绪，重启即可更新", info.latest))
                        }
                        _ => None,
                    }
                } else {
                    None
                };
                if let Some(msg) = toast_msg {
                    model.toast(&msg, cx);
                }
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    /// 切换更新源：保存选择并立即按新源重新检查（下载 / 校验 / 就绪阶段锁定）。
    pub fn set_update_source(&mut self, source: UpdateSource, cx: &mut Context<Self>) {
        let Some(req) = self.updater.set_source(source) else {
            cx.notify();
            return;
        };
        self.sync_update_prefs(cx);
        self.toast(
            &format!("已切换更新源：{}，正在重新检查…", source.label()),
            cx,
        );
        self.launch_update_check(req, cx);
        cx.notify();
    }

    /// 手动检查 / 重试 / 重新检查：清除已跳过版本后按当前源检查。
    pub fn check_update_now(&mut self, cx: &mut Context<Self>) {
        let Some(req) = self.updater.check_now() else {
            return;
        };
        self.sync_update_prefs(cx);
        self.launch_update_check(req, cx);
        cx.notify();
    }

    /// 标题栏红点：发现可用更新 / 后台下载 / 已就绪（已跳过不算）。
    pub fn has_update_available(&self) -> bool {
        self.updater.has_update_signal()
    }

    /// 标题栏更新按钮悬浮提示。
    pub fn update_button_hint(&self) -> String {
        match self.updater.phase() {
            UpdatePhase::Available(info) => format!("发现新版本 v{}", info.latest),
            UpdatePhase::Ready { info, .. } => format!("新版本 v{} 已就绪", info.latest),
            UpdatePhase::Downloading { .. } | UpdatePhase::Verifying { .. }
                if !self.updater.dialog_open() =>
            {
                "正在后台下载更新".to_string()
            }
            _ => "更新中心".to_string(),
        }
    }

    /// 标题栏后台下载进度（关闭弹窗且正在下载 / 校验时显示进度圈）。
    pub fn update_background_progress(&self) -> Option<f32> {
        if self.updater.dialog_open() {
            return None;
        }
        match self.updater.phase() {
            UpdatePhase::Verifying { .. } => Some(1.0),
            UpdatePhase::Downloading {
                info,
                downloaded,
                total,
            } => {
                let total = if *total > 0 { *total } else { info.size };
                if total > 0 {
                    Some((*downloaded as f32 / total as f32).clamp(0.0, 1.0))
                } else {
                    Some(0.0)
                }
            }
            _ => None,
        }
    }

    /// 下载当前可用更新：状态由状态机决定，进度 / 结果通过 mpsc 回传主线程。
    pub fn start_update_download(&mut self, cx: &mut Context<Self>) {
        let Some(req) = self.updater.start_download() else {
            return;
        };
        let attempt = req.attempt;
        let info = req.info;
        let token = Arc::new(AtomicBool::new(false));
        self.update_cancel = Some(token.clone());
        self.update_started_at = Some(Instant::now());
        dlog!("update: download start attempt={attempt} v{}", info.latest);
        cx.notify();

        let (tx, rx) = mpsc::channel::<UpdateDownloadMsg>();
        let info_thread = info.clone();
        std::thread::spawn(move || {
            let mut verifying_sent = false;
            let result = {
                let mut progress = |downloaded: u64, total: u64| {
                    let _ = tx.send(UpdateDownloadMsg::Progress(attempt, downloaded, total));
                    if !verifying_sent && total > 0 && downloaded >= total {
                        verifying_sent = true;
                        let _ = tx.send(UpdateDownloadMsg::Verifying(attempt));
                    }
                };
                update::download_update(&info_thread, ShellVariant::Gpui, &token, &mut progress)
            };
            let _ = tx.send(UpdateDownloadMsg::Done(attempt, result));
        });

        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(80))
                    .await;
                let mut progress = None;
                let mut verifying = None;
                let mut done = None;
                while let Ok(msg) = rx.try_recv() {
                    match msg {
                        UpdateDownloadMsg::Progress(a, d, t) => progress = Some((a, d, t)),
                        UpdateDownloadMsg::Verifying(a) => verifying = Some(a),
                        UpdateDownloadMsg::Done(a, r) => done = Some((a, r)),
                    }
                }
                let is_done = done.is_some();
                let alive = this.update(cx, |model, cx| {
                    let mut changed = false;
                    if let Some((a, d, t)) = progress {
                        let was_downloading =
                            matches!(model.updater.phase(), UpdatePhase::Downloading { .. });
                        model.updater.on_download_progress(a, d, t);
                        if was_downloading
                            && matches!(model.updater.phase(), UpdatePhase::Verifying { .. })
                        {
                            dlog!("update: verifying");
                        }
                        changed = true;
                    }
                    if let Some(a) = verifying {
                        model.updater.mark_verifying(a);
                        changed = true;
                    }
                    if let Some((a, result)) = done {
                        let cancelled = matches!(&result, Err(DownloadError::Cancelled));
                        let was_open = model.updater.dialog_open();
                        model.updater.on_download_finished(a, result);
                        model.update_cancel = None;
                        model.update_started_at = None;
                        let toast_msg = match model.updater.phase() {
                            UpdatePhase::Ready { info, .. } => {
                                dlog!("update: download ready v{}", info.latest);
                                if !was_open {
                                    Some(format!(
                                        "v{} 已下载并通过 SHA-256 校验",
                                        info.latest
                                    ))
                                } else {
                                    None
                                }
                            }
                            UpdatePhase::Available(_) if cancelled => {
                                dlog!("update: download cancelled");
                                Some("已取消下载，临时文件已清理".to_string())
                            }
                            UpdatePhase::Error { message, .. } => {
                                dlog!("update: download failed: {message}");
                                None
                            }
                            _ => None,
                        };
                        if let Some(msg) = toast_msg {
                            model.toast(&msg, cx);
                        }
                        changed = true;
                    }
                    if changed {
                        cx.notify();
                    }
                });
                if is_done || alive.is_err() {
                    break;
                }
            }
        })
        .detach();
    }

    /// 取消正在进行的下载（下载线程发现取消标记后清理临时文件）。
    pub fn cancel_update_download(&mut self, cx: &mut Context<Self>) {
        if self.updater.request_cancel_download() {
            if let Some(flag) = &self.update_cancel {
                flag.store(true, Ordering::Relaxed);
            }
            dlog!("update: cancel requested");
            cx.notify();
        }
    }

    /// 关闭更新中心；下载进行中也可以关闭（后台继续，标题栏显示进度圈）。
    pub fn close_update_dialog(&mut self, cx: &mut Context<Self>) {
        if self.update_busy || self.update_confirm_open {
            return;
        }
        let background = self.updater.close_dialog();
        if background {
            self.toast("下载将在后台继续，完成时会提示", cx);
        }
        cx.notify();
    }

    /// 跳过此版本：由状态机写入忽略版本并关闭弹窗。
    pub fn ignore_update(&mut self, cx: &mut Context<Self>) {
        let latest = match self.updater.phase() {
            UpdatePhase::Available(info) => info.latest.clone(),
            _ => return,
        };
        if self.updater.ignore_current() {
            self.sync_update_prefs(cx);
            self.toast(
                &format!("已跳过 v{latest}，可在更新中心恢复提醒"),
                cx,
            );
        }
        cx.notify();
    }

    /// 恢复被跳过的版本提醒，回到「发现更新」或直接恢复已就绪缓存。
    pub fn restore_ignored_update(&mut self, cx: &mut Context<Self>) {
        let latest = match self.updater.phase() {
            UpdatePhase::Ignored(info) => info.latest.clone(),
            _ => return,
        };
        let cached = update::restore_cached_update(ShellVariant::Gpui, update::CURRENT_VERSION);
        if self.updater.restore_ignored(cached, update::CURRENT_VERSION) {
            self.sync_update_prefs(cx);
            self.toast(&format!("已恢复 v{latest} 的更新提醒"), cx);
        }
        cx.notify();
    }

    /// 启动时自动检查开关（更新中心空闲页）。
    pub fn toggle_auto_check_update(&mut self, cx: &mut Context<Self>) {
        let on = self.updater.toggle_auto_check();
        self.sync_update_prefs(cx);
        let msg = if on {
            "已开启启动时自动检查"
        } else {
            "已关闭启动时自动检查"
        };
        self.toast(msg, cx);
    }

    /// 是否存在活动连接或录制任务（重启前确认用；Core 统一口径）。
    pub fn has_active_update_sessions(&self) -> bool {
        !self.registry.active_work().is_empty()
    }

    /// 点击「立即重启更新」：有活动工作时先弹确认，否则直接进入安装进度。
    pub fn request_update_restart(&mut self, cx: &mut Context<Self>) {
        if !matches!(self.updater.phase(), UpdatePhase::Ready { .. }) {
            return;
        }
        if self.has_active_update_sessions() {
            self.update_confirm_open = true;
            cx.notify();
        } else {
            self.begin_update_install(cx);
        }
    }

    pub fn dismiss_update_confirm(&mut self, cx: &mut Context<Self>) {
        self.update_confirm_open = false;
        cx.notify();
    }

    pub fn confirm_update_restart(&mut self, cx: &mut Context<Self>) {
        self.update_confirm_open = false;
        self.begin_update_install(cx);
    }

    /// 安装进度：预检 → Core 统一安全收口（配置 / 原始日志 / 录制区间）→ 启动替换助手并退出。
    pub fn begin_update_install(&mut self, cx: &mut Context<Self>) {
        let UpdatePhase::Ready { info, path, .. } = self.updater.phase().clone() else {
            return;
        };
        dlog!(
            "update: install start v{} -> v{} path={path}",
            info.current,
            info.latest
        );
        self.update_confirm_open = false;
        let _ = self.updater.close_dialog();
        self.update_busy = true;
        self.update_install_step = 0;
        self.update_install_from = info.current.clone();
        self.update_install_to = info.latest.clone();
        cx.notify();

        cx.spawn(async move |this, cx| {
            // 步骤 1 + 2：预检 + Core 统一安全收口
            cx.background_executor()
                .timer(Duration::from_millis(420))
                .await;
            let prepared = this.update(cx, |model, cx| {
                let error = match update::preflight_replace(std::path::Path::new(&path)) {
                    Err(e) => Some(e),
                    Ok(()) => {
                        let report = model.prepare_exit_now();
                        if report.ok() {
                            None
                        } else {
                            Some(format!(
                                "保存配置或刷写数据失败，已取消更新：{}",
                                report.errors.join("；")
                            ))
                        }
                    }
                };
                if let Some(message) = error {
                    dlog!("update: preflight/prepare failed, install aborted: {message}");
                    model.update_busy = false;
                    model.updater.show_dialog();
                    model
                        .updater
                        .set_error(UpdateErrorFrom::Install, message);
                    cx.notify();
                    false
                } else {
                    model.update_install_step = 2;
                    cx.notify();
                    true
                }
            });
            if !matches!(prepared, Ok(true)) {
                return;
            }
            // 步骤 3 / 4：由极简替换助手完成暂存、原子替换与启动
            for step in 3..=4 {
                cx.background_executor()
                    .timer(Duration::from_millis(420))
                    .await;
                let alive = this
                    .update(cx, |model, cx| {
                        model.update_install_step = step;
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    return;
                }
            }
            cx.background_executor()
                .timer(Duration::from_millis(420))
                .await;
            let _ = this.update(cx, |model, cx| {
                match update::apply_update_and_restart(std::path::Path::new(&path)) {
                    Ok(()) => {
                        dlog!("update: replace helper spawned, quitting");
                        cx.quit();
                    }
                    Err(e) => {
                        dlog!("update: apply failed: {e}");
                        model.update_busy = false;
                        model.updater.show_dialog();
                        model.updater.set_error(
                            UpdateErrorFrom::Install,
                            format!("重启更新失败：{e}"),
                        );
                        cx.notify();
                    }
                }
            });
        })
        .detach();
    }

    pub fn set_export_hex(&mut self, hex: bool, cx: &mut Context<Self>) {
        if let Some(d) = self.export_dialog.as_mut() {
            d.format_hex = hex;
            cx.notify();
        }
    }

    pub fn set_export_encoding(&mut self, enc: &str, cx: &mut Context<Self>) {
        if let Some(d) = self.export_dialog.as_mut() {
            d.encoding = enc.to_string();
            cx.notify();
        }
    }

    pub fn toggle_export_flag(&mut self, flag: ExportFlag, cx: &mut Context<Self>) {
        let Some(d) = self.export_dialog.as_mut() else {
            return;
        };
        match flag {
            ExportFlag::Ts => d.with_ts = !d.with_ts,
            ExportFlag::Kind => d.with_kind = !d.with_kind,
            ExportFlag::Sys => d.include_sys = !d.include_sys,
        }
        cx.notify();
    }

    /// 确认导出：先选保存位置，再在后台把原始日志库按选项文本化写出。
    pub fn confirm_export_dialog(&mut self, cx: &mut Context<Self>) {
        let Some(dialog) = self.export_dialog.take() else {
            return;
        };
        cx.notify();
        let src = match &dialog.target {
            ExportTarget::Auto { sid } => {
                self.registry.raw_flush(sid);
                self.registry.log_path(sid)
            }
            ExportTarget::File { path } => Some(path.clone()),
        };
        let Some(src) = src else {
            self.toast("还没有自动记录的日志文件", cx);
            return;
        };
        let opts = ExportOptions {
            format: if dialog.format_hex {
                ExportFormat::Hex
            } else {
                ExportFormat::Text
            },
            encoding: dialog.encoding.clone(),
            with_ts: dialog.with_ts,
            with_kind: dialog.with_kind,
            include_sys: dialog.include_sys,
            tz_offset_minutes: self.tz_min,
        };
        let dir = std::path::PathBuf::from(&dialog.start_dir);
        let rx = cx.prompt_for_new_path(&dir, Some(&dialog.default_name));
        cx.spawn(async move |this, cx| {
            let picked = match rx.await {
                Ok(Ok(Some(path))) => Some(path.to_string_lossy().into_owned()),
                _ => None,
            };
            let Some(dest) = picked else { return };
            let result = cx
                .background_executor()
                .spawn(async move { export_raw_to_path(&src, &dest, &opts) })
                .await;
            this.update(cx, |model, cx| match result {
                Ok(stats) => model.toast(
                    &format!(
                        "已导出 {:.1} KB（{} 条）",
                        stats.bytes as f64 / 1024.0,
                        stats.records
                    ),
                    cx,
                ),
                Err(e) => model.toast(&format!("导出失败：{e}"), cx),
            })
            .ok();
        })
        .detach();
    }

    // ── 预设 / 历史 ────────────────────────────────────────────────────

    /// 打开「新增预设」弹窗（输入框清空，发送设置取默认值）。
    pub fn open_preset_form(&mut self, cx: &mut Context<Self>) {
        let mut form = PresetFormState::default();
        form.prefill = Some((String::new(), String::new()));
        form.open_form();
        self.preset_form = form;
        cx.notify();
    }

    /// 打开「编辑预设」弹窗：与新增同一个界面，回填这一条的内容与发送设置。
    pub fn open_preset_edit(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(p) = self
            .active()
            .and_then(|s| s.presets.iter().find(|p| p.id == id))
            .cloned()
        else {
            return;
        };
        self.preset_form = PresetFormState {
            open: true,
            editing: Some(ItemRef::Preset(p.id.clone())),
            prefill: Some((p.name.clone().unwrap_or_default(), p.text.clone())),
            hex: p.hex,
            use_recv_encoding: p.use_recv_encoding,
            encoding: p.encoding.clone(),
            newline: p.newline.clone(),
            eol: p.eol.clone(),
            loop_ms: p.loop_ms,
        };
        cx.notify();
    }

    /// 打开「编辑历史」弹窗：与预设同一个界面。
    pub fn open_history_edit(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(h) = self
            .active()
            .and_then(|s| s.history.iter().find(|h| h.key == key))
            .cloned()
        else {
            return;
        };
        self.preset_form = PresetFormState {
            open: true,
            editing: Some(ItemRef::History(h.key.clone())),
            prefill: Some((h.name.clone().unwrap_or_default(), h.text.clone())),
            hex: h.hex,
            use_recv_encoding: h.use_recv_encoding,
            encoding: h.encoding.clone(),
            newline: h.newline.clone(),
            eol: h.eol.clone(),
            loop_ms: h.loop_ms,
        };
        cx.notify();
    }

    pub fn set_preset_form_hex(&mut self, hex: bool, cx: &mut Context<Self>) {
        self.preset_form.hex = hex;
        cx.notify();
    }

    pub fn set_preset_form_use_recv(&mut self, v: bool, cx: &mut Context<Self>) {
        self.preset_form.use_recv_encoding = v;
        cx.notify();
    }

    pub fn set_preset_form_encoding(&mut self, v: &str, cx: &mut Context<Self>) {
        self.preset_form.encoding = v.to_string();
        cx.notify();
    }

    pub fn set_preset_form_newline(&mut self, v: &str, cx: &mut Context<Self>) {
        self.preset_form.newline = v.to_string();
        cx.notify();
    }

    pub fn set_preset_form_eol(&mut self, v: &str, cx: &mut Context<Self>) {
        self.preset_form.eol = v.to_string();
        cx.notify();
    }

    pub fn set_preset_form_loop_ms(&mut self, ms: u32, cx: &mut Context<Self>) {
        self.preset_form.loop_ms = ms;
        cx.notify();
    }

    pub fn close_preset_form(&mut self, cx: &mut Context<Self>) {
        self.preset_form.close();
        cx.notify();
    }

    /// 弹窗里的「添加 / 保存」：正在编辑就改那一条（预设或历史），否则新增一条预设。
    ///
    /// 名称留空就保持为空（条目首行会退回显示内容）。
    pub fn save_preset(&mut self, name: String, text: String, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        if text.is_empty() {
            self.toast("预设内容不能为空", cx);
            return;
        }
        let name = (!name.trim().is_empty()).then(|| name.trim().to_string());
        let form = self.preset_form.clone();
        match form.editing.clone() {
            Some(ItemRef::Preset(id)) => {
                self.patch_active(cx, |s| {
                    if let Some(p) = s.presets.iter_mut().find(|p| p.id == id) {
                        p.name = name.clone();
                        p.text = text.clone();
                        p.hex = form.hex;
                        p.eol = form.eol.clone();
                        p.use_recv_encoding = form.use_recv_encoding;
                        p.encoding = form.encoding.clone();
                        p.newline = form.newline.clone();
                        p.loop_ms = form.loop_ms;
                    }
                });
            }
            Some(ItemRef::History(key)) => {
                self.patch_active(cx, |s| {
                    if let Some(h) = s.history.iter_mut().find(|h| h.key == key) {
                        h.name = name.clone();
                        h.text = text.clone();
                        h.hex = form.hex;
                        h.eol = form.eol.clone();
                        h.use_recv_encoding = form.use_recv_encoding;
                        h.encoding = form.encoding.clone();
                        h.newline = form.newline.clone();
                        h.loop_ms = form.loop_ms;
                        // 内容变了，去重键要跟着重算
                        h.key = util::item_key(h.hex, &h.text, &h.eol);
                    }
                    s.history.dedup_by(|a, b| a.key == b.key);
                });
            }
            None => {
                let preset = Preset {
                    id: format!("p{}", util::now_ms()),
                    name,
                    text,
                    hex: form.hex,
                    eol: form.eol,
                    checked: true,
                    use_recv_encoding: form.use_recv_encoding,
                    encoding: form.encoding,
                    newline: form.newline,
                    loop_ms: form.loop_ms,
                };
                self.patch_active(cx, |s| s.presets.push(preset));
            }
        }
        self.close_preset_form(cx);
    }

    pub fn request_remove_preset(&mut self, id: &str, cx: &mut Context<Self>) {
        let Some(s) = self.active() else { return };
        let Some(p) = s.presets.iter().find(|p| p.id == id) else {
            return;
        };
        let name = p
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| p.text.clone());
        self.confirm = Some(ConfirmRequest::DeletePreset {
            id: id.to_string(),
            name,
        });
        cx.notify();
    }

    pub fn remove_preset(&mut self, id: &str, cx: &mut Context<Self>) {
        self.patch_active(cx, |s| s.presets.retain(|p| p.id != id));
        cx.notify();
    }

    /// 删除一条历史（弹确认框）。
    pub fn request_remove_history(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(h) = self
            .active()
            .and_then(|s| s.history.iter().find(|h| h.key == key))
        else {
            return;
        };
        let name = h
            .name
            .clone()
            .filter(|n| !n.trim().is_empty())
            .unwrap_or_else(|| h.text.clone());
        self.confirm = Some(ConfirmRequest::DeleteHistoryItem {
            key: key.to_string(),
            name,
        });
        cx.notify();
    }

    pub fn remove_history_item(&mut self, key: &str, cx: &mut Context<Self>) {
        self.patch_active(cx, |s| s.history.retain(|h| h.key != key));
        cx.notify();
    }

    /// 历史条目拖进预设区：整份搬到预设末尾，并从历史里删除。
    pub fn move_history_to_preset(&mut self, key: &str, cx: &mut Context<Self>) {
        let Some(h) = self
            .active()
            .and_then(|s| s.history.iter().find(|h| h.key == key))
            .cloned()
        else {
            return;
        };
        self.patch_active(cx, |s| {
            s.history.retain(|x| x.key != key);
            s.presets.push(Preset {
                id: format!("p{}", util::now_ms()),
                name: h.name.clone(),
                text: h.text.clone(),
                hex: h.hex,
                eol: h.eol.clone(),
                checked: true,
                use_recv_encoding: h.use_recv_encoding,
                encoding: h.encoding.clone(),
                newline: h.newline.clone(),
                loop_ms: h.loop_ms,
            });
        });
        self.toast("已移动到发送预设", cx);
        cx.notify();
    }

    /// 预设拖动排序：把 `from` 位置的条目挪到 `to`。
    pub fn reorder_presets(&mut self, from: usize, to: usize, cx: &mut Context<Self>) {
        self.patch_active(cx, |s| {
            if from >= s.presets.len() || to >= s.presets.len() || from == to {
                return;
            }
            let p = s.presets.remove(from);
            s.presets.insert(to, p);
        });
        cx.notify();
    }

    pub fn toggle_preset_checked(&mut self, id: &str, checked: bool, cx: &mut Context<Self>) {
        self.patch_active(cx, |s| {
            if let Some(p) = s.presets.iter_mut().find(|p| p.id == id) {
                p.checked = checked;
            }
        });
        cx.notify();
    }

    /// 一键发送全部勾选项（依次发送，间隔 120 ms）。
    pub fn send_checked_presets(&mut self, cx: &mut Context<Self>) {
        let id = self.active_id.clone();
        let Some(items) = self.session(&id).map(|s| {
            s.presets
                .iter()
                .filter(|p| p.checked)
                .map(|p| p.to_send_item())
                .collect::<Vec<_>>()
        }) else {
            return;
        };
        if items.is_empty() {
            self.toast("没有勾选任何预设", cx);
            return;
        }
        for (i, item) in items.into_iter().enumerate() {
            if i == 0 {
                self.send_item(&id, &item, cx);
            } else {
                let sid = id.clone();
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(Duration::from_millis(120))
                        .await;
                    this.update(cx, |model, cx| model.send_item(&sid, &item, cx))
                        .ok();
                })
                .detach();
            }
        }
        cx.notify();
    }

    pub fn clear_history(&mut self, cx: &mut Context<Self>) {
        self.patch_active(cx, |s| s.history.clear());
        cx.notify();
    }

    /// 双击预设 / 历史：填充到发送框。
    pub fn fill_draft(&mut self, item: &SendItem, cx: &mut Context<Self>) {
        self.patch_active(cx, |s| apply_fill_draft(s, item));
        self.toast("已填充到发送窗口", cx);
        cx.notify();
    }

    // ── 设置 ────────────────────────────────────────────────────────────

    pub fn update_settings<F>(&mut self, cx: &mut Context<Self>, f: F)
    where
        F: FnOnce(&mut Settings),
    {
        f(&mut self.settings);
        theme::apply_theme(&mut **cx, &self.settings);
        let settings = self.settings.clone();
        let panels: Vec<Entity<LogPanel>> = self.panels.values().cloned().collect();
        for panel in panels {
            panel.update(cx, |panel, cx| panel.set_settings(&settings, cx));
        }
        self.schedule_persist(cx);
        cx.notify();
    }

    /// 系统外观变化时调用：只有「自动（跟随系统）」模式需要重新应用主题与面板配色。
    pub fn sync_system_theme(&mut self, cx: &mut Context<Self>) {
        if self.settings.theme != ThemeMode::Auto {
            return;
        }
        theme::apply_theme(&mut **cx, &self.settings);
        let settings = self.settings.clone();
        let panels: Vec<Entity<LogPanel>> = self.panels.values().cloned().collect();
        for panel in panels {
            panel.update(cx, |panel, cx| panel.set_settings(&settings, cx));
        }
        cx.notify();
    }

    pub fn apply_style_preset(&mut self, id: StyleId, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| theme::apply_preset_to_settings(s, id));
    }

    pub fn set_settings_tab(&mut self, tab: SettingsTab, cx: &mut Context<Self>) {
        self.settings_tab = tab;
        self.capturing = None;
        cx.notify();
    }

    pub fn begin_capture(&mut self, id: ShortcutId, cx: &mut Context<Self>) {
        self.capturing = Some(id);
        cx.notify();
    }

    pub fn clear_shortcut(&mut self, id: ShortcutId, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| {
            s.shortcuts.insert(id, String::new());
        });
        self.capturing = None;
    }

    pub fn reset_shortcuts(&mut self, cx: &mut Context<Self>) {
        self.update_settings(cx, |s| {
            s.shortcuts = serialtools_core::types::default_shortcuts()
        });
    }

    /// 录入快捷键：把按键写成组合串并结束录入。
    pub fn capture_shortcut(&mut self, combo: String, cx: &mut Context<Self>) {
        let Some(id) = self.capturing.take() else {
            return;
        };
        self.update_settings(cx, |s| {
            s.shortcuts.insert(id, combo);
        });
        cx.notify();
    }

    pub fn pick_dir(&mut self, record: bool, cx: &mut Context<Self>) {
        let options = gpui_kit::PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("选择目录".into()),
        };
        let rx = cx.prompt_for_paths(options);
        cx.spawn(async move |this, cx| {
            let picked = match rx.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    Some(paths[0].to_string_lossy().into_owned())
                }
                _ => None,
            };
            let Some(path) = picked else { return };
            this.update(cx, |model, cx| {
                model.update_settings(cx, |s| {
                    if record {
                        s.record_dir = path;
                    } else {
                        s.log_dir = path;
                    }
                });
            })
            .ok();
        })
        .detach();
    }

    // ── 落盘 ────────────────────────────────────────────────────────────

    fn snapshot_sessions(&self) -> (Vec<SessionSnapshot>, usize) {
        let snap = self
            .sessions
            .iter()
            .map(SessionSnapshot::from_session)
            .collect();
        let idx = self
            .sessions
            .iter()
            .position(|s| s.id == self.active_id)
            .unwrap_or(0);
        (snap, idx)
    }

    /// 400 ms 防抖后写盘；拖动滑块这类连续改动只会落盘一次。
    pub fn schedule_persist(&mut self, cx: &mut Context<Self>) {
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor().timer(PERSIST_DEBOUNCE).await;
            this.update(cx, |model, _| model.save_config_now()).ok();
        });
        self.persist_task = Some(task);
    }

    /// 组装当前完整配置快照（含从 UI 会话列表刷新后的 sessions / activeIndex）。
    pub fn config_snapshot(&mut self) -> AppConfig {
        let (sessions, active_index) = self.snapshot_sessions();
        self.settings.sessions = sessions;
        self.settings.active_index = active_index;
        AppConfig {
            commands: self.legacy_commands.clone(),
            settings: self.settings.clone(),
        }
    }

    /// 立即写盘（绕过防抖）。
    pub fn save_config_now(&mut self) {
        let cfg = self.config_snapshot();
        if let Err(e) = self.registry.save_config(&cfg) {
            dlog!("config: save failed: {e}");
            eprintln!("[serialtools] 保存配置失败：{e}");
        }
    }

    /// 统一安全退出收口（普通关闭窗口 / 更新重启共用）：
    /// 保存配置 + 刷写原始日志 + 结束录制区间，全部交给 Core。
    ///
    /// 幂等、尽力而为；返回报告由调用方记录或决定是否中止更新。
    pub fn prepare_exit_now(&mut self) -> ExitReport {
        /* 取消尚未触发的防抖落盘任务，避免退出过程中再启动一次保存 */
        self.persist_task = None;
        let cfg = self.config_snapshot();
        let report = self.registry.prepare_exit(Some(&cfg), util::now_ms());
        if !report.ok() {
            dlog!("exit: prepare_exit errors: {:?}", report.errors);
        } else {
            dlog!(
                "exit: prepared config_saved={} flushed_sessions={} ended_recordings={}",
                report.config_saved,
                report.flushed_sessions,
                report.ended_recordings
            );
        }
        report
    }

    // ── 提示与确认 ──────────────────────────────────────────────────────

    pub fn toast(&mut self, msg: &str, cx: &mut Context<Self>) {
        self.toast = Some(SharedString::from(msg.to_string()));
        let task = cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(2200))
                .await;
            this.update(cx, |model, cx| {
                model.toast = None;
                cx.notify();
            })
            .ok();
        });
        self.toast_task = Some(task);
        cx.notify();
    }

    pub fn set_confirm(&mut self, request: ConfirmRequest, cx: &mut Context<Self>) {
        self.confirm = Some(request);
        cx.notify();
    }

    pub fn cancel_confirm(&mut self, cx: &mut Context<Self>) {
        self.confirm = None;
        cx.notify();
    }

    pub fn enable_renaming(&mut self, id: &str, cx: &mut Context<Self>) {
        self.renaming = Some(id.to_string());
        cx.notify();
    }
}

/// 返回是否确有重命名状态被取消；调用方据此决定是否重绘。
fn cancel_rename_state(renaming: &mut Option<String>) -> bool {
    renaming.take().is_some()
}

/// 双击填充规则：文本项携带自己的结尾；HEX 项不改当前 eol。
fn apply_fill_draft(session: &mut Session, item: &SendItem) {
    session.draft = item.text.clone();
    session.send.hex = item.hex;
    if !item.hex {
        session.send.eol = item.eol.clone();
    }
}

fn loop_key(sid: &str, item: &SendItem) -> String {
    format!("{sid}|{}", util::item_key(item.hex, &item.text, &item.eol))
}

fn record_history(s: &mut Session, item: &SendItem) {
    let key = util::item_key(item.hex, &item.text, &item.eol);
    let mut next = Vec::with_capacity(s.history.len() + 1);
    next.push(serialtools_core::types::HistoryItem {
        key: key.clone(),
        ts: util::now_ms(),
        name: item.name.clone(),
        text: item.text.clone(),
        hex: item.hex,
        eol: item.eol.clone(),
        use_recv_encoding: item.use_recv_encoding,
        encoding: item.encoding.clone(),
        newline: item.newline.clone(),
        loop_ms: item.loop_ms,
    });
    next.extend(s.history.iter().filter(|h| h.key != key).cloned());
    next.truncate(HIST_LIMIT);
    s.history = next;
}

#[cfg(test)]
mod tests {
    use super::{
        apply_fill_draft, apply_first_serial_port, cancel_rename_state, export_file_name_at,
        resolve_dir, ConfirmRequest, PresetFormState, RenamePressState,
    };
    use serialtools_core::types::{SendItem, Session, Tab};
    use serialtools_core::{ActiveConnection, ActiveRecording, ActiveWork, PortItem};

    #[test]
    fn rename_press_drag_outside_does_not_commit() {
        // 框内按下 → 拖到框外松手：文本选择，不该提交改名
        let mut st = RenamePressState::default();
        st.press_inside();
        assert!(st.take_outside_release(), "框内拖选到外面松手不应提交改名");
    }

    #[test]
    fn rename_press_click_outside_commits() {
        // 框外按下 → 框外松手：点击外面，要提交改名
        let mut st = RenamePressState::default();
        st.press_outside();
        assert!(!st.take_outside_release(), "点击输入框外面应提交改名");
    }

    #[test]
    fn rename_press_release_inside_clears_flag() {
        // 框内按下 → 框内松手（普通点击）→ 之后的框外松手是「点击外面」
        let mut st = RenamePressState::default();
        st.press_inside();
        st.release_inside();
        assert!(!st.take_outside_release());
    }

    #[test]
    fn rename_press_drag_outside_does_not_block_next_click() {
        // 拖选一次之后标记必须清干净，不能让下一次「点击外面」失效
        let mut st = RenamePressState::default();
        st.press_inside();
        assert!(st.take_outside_release());
        st.press_outside();
        assert!(!st.take_outside_release(), "拖选之后仍要能点击外面提交改名");
    }

    #[test]
    fn rename_press_outside_press_clears_stale_flag() {
        // 兜底：框内按下后没在框内松开（事件被吞），框外按下要把残留标记清掉
        let mut st = RenamePressState::default();
        st.press_inside();
        st.press_outside();
        assert!(
            !st.take_outside_release(),
            "残留标记不能让改名再也退不出编辑态"
        );
    }

    #[test]
    fn escape_cancel_clears_only_renaming_state() {
        let mut renaming = Some("s1".to_string());
        assert!(cancel_rename_state(&mut renaming));
        assert_eq!(renaming, None);
        assert!(!cancel_rename_state(&mut renaming));
    }

    #[test]
    fn preset_form_hex_resets_without_touching_session_send_options() {
        let mut form = PresetFormState::default();
        let session = Session::default();
        let session_hex_before = session.send.hex;
        form.open_form();
        form.hex = true;
        assert!(form.open);
        assert!(form.hex);
        assert_eq!(
            session.send.hex, session_hex_before,
            "表单开关不能修改当前会话发送 HEX"
        );

        form.close();
        assert!(!form.open);
        assert!(!form.hex);
        assert!(form.editing.is_none());
        assert!(form.prefill.is_none());
        assert_eq!(session.send.hex, session_hex_before);
    }

    #[test]
    fn fill_draft_text_and_hex_follow_reference_rules() {
        let mut s = Session::default();
        s.send.eol = "\\n".into();
        apply_fill_draft(
            &mut s,
            &SendItem {
                text: "AT".into(),
                hex: false,
                eol: "\\r\\n".into(),
                ..SendItem::default()
            },
        );
        assert_eq!(s.draft, "AT");
        assert!(!s.send.hex);
        assert_eq!(s.send.eol, "\\r\\n");

        apply_fill_draft(
            &mut s,
            &SendItem {
                text: "AA 55".into(),
                hex: true,
                eol: String::new(),
                ..SendItem::default()
            },
        );
        assert_eq!(s.draft, "AA 55");
        assert!(s.send.hex);
        assert_eq!(s.send.eol, "\\r\\n", "HEX 填充不能清空已有结尾");
    }

    #[test]
    fn first_serial_port_only_fills_empty_serial_sessions() {
        let mut empty = Session::default();
        empty.tab = Tab::Serial;
        let mut chosen = Session::default();
        chosen.tab = Tab::Serial;
        chosen.params.serial.port = "COM9".into();
        let mut network = Session::default();
        network.tab = Tab::Net;
        let mut sessions = vec![empty, chosen, network];
        let ports = vec![PortItem {
            name: "COM3".into(),
            desc: String::new(),
            detail: String::new(),
        }];
        apply_first_serial_port(&mut sessions, &ports);
        assert_eq!(sessions[0].params.serial.port, "COM3");
        assert_eq!(sessions[1].params.serial.port, "COM9");
        assert!(sessions[2].params.serial.port.is_empty());
    }

    #[test]
    fn resolve_dir_prefers_custom_then_default() {
        assert_eq!(
            resolve_dir("", r"C:\default\logs").as_deref(),
            Some(r"C:\default\logs")
        );
        assert_eq!(
            resolve_dir(r"D:\mine", r"C:\default\logs").as_deref(),
            Some(r"D:\mine")
        );
        assert_eq!(resolve_dir("   ", ""), None);
    }

    #[test]
    fn export_name_matches_tauri_layout() {
        let name = export_file_name_at("COM3", "2026-12-12 17-30-12-123");
        assert_eq!(name, "[COM3] 2026-12-12_173012.log");
    }

    #[test]
    fn export_name_sanitizes_illegal_characters() {
        let name = export_file_name_at("TCP :502", "2026-12-12 08-05-01-000");
        assert_eq!(name, "[TCP _502] 2026-12-12_080501.log");
        // 空名字回退成 log，超长按 24 字符截断
        assert!(export_file_name_at("  ", "2026-12-12 00-00-00-000").starts_with("[log] "));
        let long = export_file_name_at(&"x".repeat(40), "2026-12-12 00-00-00-000");
        assert_eq!(long, format!("[{}] 2026-12-12_000000.log", "x".repeat(24)));
    }

    #[test]
    fn confirm_texts_match_reference_wording() {
        let active = ActiveWork {
            connections: vec![ActiveConnection {
                id: "s1".into(),
                kind: "serial".into(),
                label: "COM3 @ 115200".into(),
                waiting: false,
            }],
            recordings: vec![],
        };
        let c = ConfirmRequest::ExitApp {
            active: active.clone(),
        };
        assert_eq!(c.title(), "有 1 个接口仍在连接中");
        assert_eq!(c.confirm_text(), "关闭并退出");
        let with_rec = ConfirmRequest::ExitApp {
            active: ActiveWork {
                connections: active.connections.clone(),
                recordings: vec![ActiveRecording {
                    session: "s1".into(),
                    path: "C:/records/r.db".into(),
                    paused: false,
                }],
            },
        };
        assert_eq!(with_rec.title(), "有 1 个接口仍在连接中，1 个录制任务进行中");
        assert!(with_rec.description().contains("刷写原始日志与录制文件"));
        let c = ConfirmRequest::CloseSession {
            id: "s".into(),
            name: "COM3".into(),
            waiting: false,
            open: true,
        };
        assert!(c.description().contains("COM3"));
        assert_eq!(c.title(), "强制关闭选项卡？");
        let c = ConfirmRequest::CloseSession {
            id: "s".into(),
            name: "接口 2".into(),
            waiting: false,
            open: false,
        };
        assert_eq!(c.title(), "关闭选项卡？");
        assert_eq!(c.confirm_text(), "关闭");
        assert!(c.description().contains("接口 2"));
    }
}
