//! ?????????????????????????

use std::collections::HashMap;

use serde::{Deserialize, Serialize};

use super::session::{Preset, SessionSnapshot};
use super::ui::{values_v3, Density, ThemeMode};
use crate::update::UpdateSource;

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
