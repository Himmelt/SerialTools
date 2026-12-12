//! 主题系统：设计令牌 + 主题应用。
//!
//! 视觉基准是 `Tauri2/ui-react/src/styles/tokens.css` 与 `app.css`：
//!
//! - [`Palette`] 逐个对应 CSS 里的颜色变量（浅色 / 暗色两套）；
//! - [`Metrics`] 对应「密度与细节」——圆角、控件高度、间距、描边 / 阴影 / 实底标签等；
//! - [`AppTheme`] 是视图读取的「当前主题」，由 [`apply_theme`] 从
//!   `core::types::Settings` 算出来，同时写进业务全局与 gpui-component 的 `Theme`。
//!
//! 业务视图只读 [`AppTheme`]（通过 [`DesignTheme::design`]），不直接碰底层主题字段；
//! 样式统一由 `crate::components` 里的封装组件按当前主题与密度生成。

use gpui_kit::component::{ActiveTheme as _, Theme as KitTheme, ThemeColor, ThemeMode as KitThemeMode};
use gpui_kit::*;

use serialtools_core::types::{Density, LineDir, Settings, StyleId, StyleValues, ThemeMode};

// ── 设计令牌：字体 ──────────────────────────────────────────────────────

/// 设计令牌里与字体相关的常量。
///
/// **字体族不改写 gpui-component 的主题**：GPUI 在排版到未安装的字体族时会 panic，
/// 而框架自带的探测（`mono_font::resolve_default_mono_font`）只在平台默认族缺失时
/// 才会换字体，手写族名反而更危险。这里只把 CSS 的字体栈记录下来，供确实需要
/// 指定字体的地方使用。
pub mod font {
    /// 界面字体（CSS `--font` 的首选族）。
    pub const SANS: &str = "Segoe UI";
    /// 界面字体的中文回退。
    pub const SANS_CJK: &str = "Microsoft YaHei";
    /// 等宽字体（CSS `--mono` 的首选族）。
    pub const MONO: &str = "Cascadia Mono";
    /// 等宽字体的回退。
    pub const MONO_FALLBACK: &str = "Consolas";
    /// 基准字号（CSS `--font: 13px/1.6`）。
    pub const SIZE: f32 = 13.0;
    /// 基准行高倍数。
    pub const LINE_HEIGHT: f32 = 1.6;
    /// 卡片标题字号（`.card-h h4` / `.cap`：11px）。
    pub const CAPTION_SIZE: f32 = 11.0;
    /// 次要说明文字字号（`.hint` / `.unit`：12px）。
    pub const HINT_SIZE: f32 = 12.0;
    /// 小号控件字号（`.btn.sm`：12px）。
    pub const SMALL_SIZE: f32 = 12.0;
}

// ── 颜色工具 ────────────────────────────────────────────────────────────

/// 框架解析出的等宽字体族。
///
/// GPUI 排版到未安装的字体族会 panic，所以等宽文本一律用这个值，
/// 而不是 [`font::MONO`] 里记录的 CSS 首选族名。
pub fn mono_family(cx: &App) -> SharedString {
    cx.theme().mono_font_family.clone()
}

/// 框架解析出的界面字体族。
pub fn sans_family(cx: &App) -> SharedString {
    cx.theme().font_family.clone()
}

/// `#rrggbb` 数值转颜色。
fn hex(value: u32) -> Hsla {
    rgb(value).into()
}

/// `#rrggbb` 数值 + 透明度。
fn hex_alpha(value: u32, alpha: f32) -> Hsla {
    let color: Hsla = rgb(value).into();
    color.alpha(alpha)
}

/// 解析 `#rrggbb` / `#rrggbbaa`（配置里的强调色、标签色都是这个格式）。
///
/// 解析失败返回 `None`，调用方回退到默认值——配置里写坏一个颜色不该让界面崩掉。
pub fn parse_hex(text: &str) -> Option<Hsla> {
    let digits = text.trim().trim_start_matches('#');
    if (digits.len() != 6 && digits.len() != 8) || !digits.bytes().all(|b| b.is_ascii_hexdigit())
    {
        return None;
    }
    let channel = |ix: usize| u8::from_str_radix(&digits[ix..ix + 2], 16).ok();
    let value = u32::from_str_radix(&digits[0..6], 16).ok()?;
    let alpha = match digits.len() {
        8 => channel(6)? as f32 / 255.0,
        _ => 1.0,
    };
    Some(hex_alpha(value, alpha))
}

/// 解析十六进制颜色，失败时回退。
pub fn parse_hex_or(text: &str, fallback: Hsla) -> Hsla {
    parse_hex(text).unwrap_or(fallback)
}

/// 按 sRGB 通道整体乘以系数（等价于 Tauri2 的 `shade`）。
pub fn shade(color: Hsla, factor: f32) -> Hsla {
    let rgba: Rgba = color.into();
    Rgba {
        r: (rgba.r * factor).clamp(0.0, 1.0),
        g: (rgba.g * factor).clamp(0.0, 1.0),
        b: (rgba.b * factor).clamp(0.0, 1.0),
        a: rgba.a,
    }
    .into()
}

/// 强调色上的前景色：亮度够高用深色字，否则用白字（等价于 Tauri2 的 `onAccent`）。
pub fn on_accent(accent: Hsla) -> Hsla {
    let rgba: Rgba = accent.into();
    let luma = 0.299 * rgba.r + 0.587 * rgba.g + 0.114 * rgba.b;
    if luma > 0.62 {
        hex(0x111827)
    } else {
        hex(0xffffff)
    }
}

// ── 调色板 ──────────────────────────────────────────────────────────────

/// 一套配色：与 `tokens.css` 的变量一一对应。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Palette {
    /// `--bg` 应用底色
    pub bg: Hsla,
    /// `--panel` 卡片 / 面板底色
    pub panel: Hsla,
    /// `--panel-2` 控件底色（输入框、下拉、设置行）
    pub panel_2: Hsla,
    /// `--ctl` 次要按钮 / 标签底色
    pub ctl: Hsla,
    /// `--ctl-hover`
    pub ctl_hover: Hsla,
    /// `--hover` 列表行悬停底色
    pub hover: Hsla,
    /// `--text` 正文
    pub text: Hsla,
    /// `--dim` 次要文字
    pub dim: Hsla,
    /// `--dim-2` 更弱的文字（时间戳、单位）
    pub dim_2: Hsla,
    /// `--hairline` 描边
    pub hairline: Hsla,
    /// `--track` 轨道 / 分界线握把
    pub track: Hsla,
    /// `--ok`
    pub ok: Hsla,
    /// `--warn`
    pub warn: Hsla,
    /// `--err`
    pub err: Hsla,
    /// `--rx`
    pub rx: Hsla,
    /// `--sys`
    pub sys: Hsla,
    /// `--tint-rx` 日志 RX 行淡色底
    pub tint_rx: Hsla,
    /// `--shadow-card` 第一层（贴边细影）
    pub shadow_card_1: Hsla,
    /// `--shadow-card` 第二层（大范围柔影）
    pub shadow_card_2: Hsla,
    /// `--shadow-pop` 浮层阴影
    pub shadow_pop: Hsla,
    /// `--shadow-pop` 的纵向偏移
    pub shadow_pop_y: f32,
    /// `.dlg-overlay` 遮罩
    pub overlay: Hsla,
}

impl Palette {
    /// 浅色配色（`html[data-theme="light"]`）。
    pub fn light() -> Self {
        Self {
            bg: hex(0xf4f5f9),
            panel: hex(0xffffff),
            panel_2: hex(0xfafbfd),
            ctl: hex(0xf1f3f7),
            ctl_hover: hex(0xe7eaf1),
            hover: hex(0xf5f6fa),
            text: hex(0x1c2130),
            dim: hex(0x6b7385),
            dim_2: hex(0x9aa2b1),
            hairline: hex(0xe6e9ef),
            track: hex(0xd5d9e2),
            ok: hex(0x16a34a),
            warn: hex(0xd97706),
            err: hex(0xdc2626),
            rx: hex(0x0f766e),
            sys: hex(0x6b7385),
            tint_rx: hex_alpha(0x0f766e, 0.08),
            shadow_card_1: hex_alpha(0x101828, 0.05),
            shadow_card_2: hex_alpha(0x101828, 0.06),
            shadow_pop: hex_alpha(0x101828, 0.16),
            shadow_pop_y: 12.0,
            overlay: hex_alpha(0x0f1218, 0.45),
        }
    }

    /// 暗色配色（`html[data-theme="dark"]`）。
    pub fn dark() -> Self {
        Self {
            bg: hex(0x12141a),
            panel: hex(0x1a1d25),
            panel_2: hex(0x1f232c),
            ctl: hex(0x262b36),
            ctl_hover: hex(0x303643),
            hover: hex(0x232833),
            text: hex(0xe3e7ef),
            dim: hex(0x8b94a6),
            dim_2: hex(0x6a7385),
            hairline: hex(0x2b313d),
            track: hex(0x3a4252),
            ok: hex(0x22c55e),
            warn: hex(0xf59e0b),
            err: hex(0xef4444),
            rx: hex(0x2dd4bf),
            sys: hex(0x8b94a6),
            tint_rx: hex_alpha(0x2dd4bf, 0.12),
            shadow_card_1: hex_alpha(0x000000, 0.30),
            shadow_card_2: hex_alpha(0x000000, 0.28),
            shadow_pop: hex_alpha(0x000000, 0.50),
            shadow_pop_y: 14.0,
            overlay: hex_alpha(0x0f1218, 0.45),
        }
    }

    /// 按明暗取配色。
    pub fn for_mode(mode: ThemeMode) -> Self {
        match mode {
            ThemeMode::Light => Self::light(),
            ThemeMode::Dark => Self::dark(),
        }
    }
}

// ── 密度与细节 ──────────────────────────────────────────────────────────

/// 密度与圆角：对应 CSS 里的 `--radius*` / `--ctl-h` / `--gap*` 与几个开关。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// `--radius` 卡片圆角
    pub radius: Pixels,
    /// `--radius-ctl` 控件圆角（`round(radius * 0.7)`）
    pub radius_ctl: Pixels,
    /// `--radius-sm` 小圆角（`round(radius * 0.55)`）
    pub radius_sm: Pixels,
    /// `--ctl-h` 控件高度
    pub ctl_h: Pixels,
    /// `--gap` 卡片间距
    pub gap: Pixels,
    /// `--gap-pane` 分栏间距
    pub pane_gap: Pixels,
    /// `--row-gap` 表单行距
    pub row_gap: Pixels,
    /// `--ln-radius` 日志行圆角
    pub log_radius: Pixels,
    /// `--ln-pad` 的纵向内边距
    pub log_pad_y: Pixels,
    /// `--card-border` 是否描边
    pub card_border: bool,
    /// `--shadow-card` 是否给阴影
    pub card_shadow: bool,
    /// `--ln-bg-rx` / `--ln-bg-tx` 日志整行淡色底
    pub log_tint: bool,
    /// `--tag-bg` 方向标签实底
    pub tag_solid: bool,
    /// `--btn-pill` 胶囊按钮
    pub pill_buttons: bool,
}

impl Metrics {
    /// 由配置的圆角与密度算出全部度量。
    pub fn new(radius: f32, density: &Density) -> Self {
        let radius = radius.max(0.0);
        Self {
            radius: px(radius),
            radius_ctl: px((radius * 0.7).round()),
            radius_sm: px((radius * 0.55).round()),
            ctl_h: px(density.ctl_h.max(16.0)),
            gap: px(density.gap.max(0.0)),
            pane_gap: px(density.pane_gap.max(0.0)),
            row_gap: px(density.row_gap.max(0.0)),
            log_radius: px(density.log_radius.max(0.0)),
            log_pad_y: px(density.log_pad_y.max(0.0)),
            card_border: density.card_border,
            card_shadow: density.card_shadow,
            log_tint: density.log_tint,
            tag_solid: density.tag_solid,
            pill_buttons: density.pill_buttons,
        }
    }

    /// 按钮圆角：胶囊预设下取整圆角（CSS `calc(var(--radius-ctl) + var(--btn-pill) * 999px)`）。
    pub fn button_radius(&self) -> Pixels {
        if self.pill_buttons {
            px(9999.)
        } else {
            self.radius_ctl
        }
    }

    /// 小号按钮高度（`.btn.sm` 固定 26px）。
    pub fn small_ctl_h(&self) -> Pixels {
        px(26.)
    }

    /// 小号控件的圆角（分段控件内层：比控件圆角小 2px）。
    pub fn inset_radius(&self) -> Pixels {
        px((f32::from(self.radius_ctl) - 2.0).max(0.0))
    }
}

// ── 当前主题 ────────────────────────────────────────────────────────────

/// 视图读取的当前主题。
#[derive(Clone, Debug, PartialEq)]
pub struct AppTheme {
    /// 明暗（配置里的 `theme`）
    pub mode: ThemeMode,
    /// 是否暗色
    pub dark: bool,
    /// `--accent`
    pub accent: Hsla,
    /// `--accent-hover`（暗色提亮、浅色压暗）
    pub accent_hover: Hsla,
    /// `--on-accent`
    pub on_accent: Hsla,
    /// `--ring` 焦点环
    pub ring: Hsla,
    /// `--tint-tx` 日志 TX 行淡色底
    pub tint_tx: Hsla,
    /// 配色
    pub colors: Palette,
    /// 密度与圆角
    pub metrics: Metrics,
    /// 日志方向标签前景 / 背景（配置页可逐个覆盖）
    pub tag_tx_fg: Hsla,
    pub tag_tx_bg: Hsla,
    pub tag_rx_fg: Hsla,
    pub tag_rx_bg: Hsla,
    pub tag_sys_fg: Hsla,
    pub tag_sys_bg: Hsla,
    /// LF / CR / 其他不可见字符标签的配色
    pub lf_fg: Hsla,
    pub lf_bg: Hsla,
    pub cr_fg: Hsla,
    pub cr_bg: Hsla,
    pub invis_fg: Hsla,
    pub invis_bg: Hsla,
    /// 日志区字号（配置 `logFontSize`）
    pub log_font_size: Pixels,
}

impl AppTheme {
    /// 由完整配置构造主题。
    pub fn from_settings(settings: &Settings) -> Self {
        let mut theme = Self::from_values(&StyleValues {
            theme: settings.theme,
            accent: settings.accent.clone(),
            radius: settings.radius,
            density: settings.density.clone(),
        });

        let c = theme.colors;
        theme.tag_tx_fg = parse_hex_or(&settings.tag_tx_fg, theme.accent);
        theme.tag_tx_bg = parse_hex_or(&settings.tag_tx_bg, c.ctl);
        theme.tag_rx_fg = parse_hex_or(&settings.tag_rx_fg, c.rx);
        theme.tag_rx_bg = parse_hex_or(&settings.tag_rx_bg, c.ctl);
        theme.tag_sys_fg = parse_hex_or(&settings.tag_sys_fg, c.sys);
        theme.tag_sys_bg = parse_hex_or(&settings.tag_sys_bg, c.ctl);
        theme.lf_fg = parse_hex_or(&settings.lf_fg, c.warn);
        theme.lf_bg = parse_hex_or(&settings.lf_bg, c.ctl);
        theme.cr_fg = parse_hex_or(&settings.cr_fg, c.warn);
        theme.cr_bg = parse_hex_or(&settings.cr_bg, c.ctl);
        theme.invis_fg = parse_hex_or(&settings.invis_tag_fg, c.warn);
        theme.invis_bg = parse_hex_or(&settings.invis_tag_bg, c.ctl);
        theme.log_font_size = px(settings.log_font_size.clamp(8.0, 32.0));
        theme
    }

    /// 由风格预设值构造主题（标签色取主题默认值）。
    pub fn from_values(values: &StyleValues) -> Self {
        let dark = values.theme == ThemeMode::Dark;
        let colors = Palette::for_mode(values.theme);
        let accent = parse_hex_or(&values.accent, hex(0x5b4be0));
        let on_accent = on_accent(accent);

        Self {
            mode: values.theme,
            dark,
            accent,
            accent_hover: shade(accent, if dark { 1.15 } else { 0.88 }),
            on_accent,
            ring: accent.alpha(if dark { 0.4 } else { 0.28 }),
            tint_tx: accent.alpha(if dark { 0.14 } else { 0.08 }),
            colors,
            metrics: Metrics::new(values.radius, &values.density),
            tag_tx_fg: accent,
            tag_tx_bg: colors.ctl,
            tag_rx_fg: colors.rx,
            tag_rx_bg: colors.ctl,
            tag_sys_fg: colors.sys,
            tag_sys_bg: colors.ctl,
            lf_fg: colors.warn,
            lf_bg: colors.ctl,
            cr_fg: colors.warn,
            cr_bg: colors.ctl,
            invis_fg: colors.warn,
            invis_bg: colors.ctl,
            log_font_size: px(12.5),
        }
    }

    /// 方向标签的（前景, 背景）：优先用配置里的标签色。
    pub fn tag_colors(&self, dir: LineDir) -> (Hsla, Hsla) {
        match dir {
            LineDir::Tx => (self.tag_tx_fg, self.tag_tx_bg),
            LineDir::Rx => (self.tag_rx_fg, self.tag_rx_bg),
            LineDir::Sys => (self.tag_sys_fg, self.tag_sys_bg),
        }
    }

    /// 方向标签的主题色版本：实底（`tag_solid`）用控件底 + 正文色，否则透明底 + 次要色。
    pub fn themed_tag_colors(&self, dir: LineDir) -> (Hsla, Hsla) {
        let fg = match dir {
            LineDir::Tx => self.accent,
            LineDir::Rx => self.colors.rx,
            LineDir::Sys => self.colors.sys,
        };
        if self.metrics.tag_solid {
            (self.colors.text, self.colors.ctl)
        } else {
            (fg, Hsla::transparent_black())
        }
    }

    /// 日志整行底色：`log_tint` 关闭时为透明。
    pub fn log_line_bg(&self, dir: LineDir) -> Hsla {
        if !self.metrics.log_tint {
            return Hsla::transparent_black();
        }
        match dir {
            LineDir::Rx => self.colors.tint_rx,
            LineDir::Tx => self.tint_tx,
            LineDir::Sys => Hsla::transparent_black(),
        }
    }

    /// 卡片阴影：对应 `--shadow-card`。
    ///
    /// GPUI 的 `blur_radius` 是高斯标准差，CSS 的 blur 是它的两倍，这里按一半取值。
    /// `card_shadow` 关闭时返回空向量（对应 `html[data-shadow="off"]`）。
    pub fn card_shadows(&self) -> Vec<BoxShadow> {
        if !self.metrics.card_shadow {
            return Vec::new();
        }
        vec![
            BoxShadow::new(px(0.), px(1.), self.colors.shadow_card_1).blur_radius(px(1.)),
            BoxShadow::new(px(0.), px(8.), self.colors.shadow_card_2).blur_radius(px(12.)),
        ]
    }

    /// 浮层阴影：对应 `--shadow-pop`（下拉、右键菜单、对话框、轻提示）。
    pub fn pop_shadows(&self) -> Vec<BoxShadow> {
        vec![
            BoxShadow::new(
                px(0.),
                px(self.colors.shadow_pop_y),
                self.colors.shadow_pop,
            )
            .blur_radius(px(self.colors.shadow_pop_y * 4.0 / 3.0 / 2.0)),
        ]
    }
}

impl Global for AppTheme {}

/// 读取当前主题。
pub trait DesignTheme {
    /// 当前主题。必须先调用过 [`apply_theme`]（或 [`ensure_theme`]）。
    fn design(&self) -> &AppTheme;

    /// 主题尚未安装时返回 `None`。
    fn try_design(&self) -> Option<&AppTheme>;
}

impl DesignTheme for App {
    fn design(&self) -> &AppTheme {
        self.global::<AppTheme>()
    }

    fn try_design(&self) -> Option<&AppTheme> {
        self.has_global::<AppTheme>()
            .then(|| self.global::<AppTheme>())
    }
}

// ── 主题应用 ────────────────────────────────────────────────────────────

/// 把配置里的外观应用到 `App`：业务全局 + gpui-component 的 `Theme`。
///
/// 入口函数。`gpui_kit::init(cx)` 之后调用一次，之后每次外观设置变化再调用一次。
pub fn apply_theme(cx: &mut App, settings: &Settings) {
    let theme = AppTheme::from_settings(settings);
    install(cx, theme);
}

/// 应用一套风格预设（v1 ~ v4），返回写入的外观值供调用方落盘。
pub fn apply_style_preset(cx: &mut App, id: StyleId) -> StyleValues {
    let values = preset_values(id);
    install(cx, AppTheme::from_values(&values));
    values
}

/// 取出某套风格预设的外观值。
pub fn preset_values(id: StyleId) -> StyleValues {
    serialtools_core::types::style_presets()
        .into_iter()
        .find(|preset| preset.id == id)
        .map(|preset| preset.values)
        .unwrap_or_default()
}

/// 把某套风格预设写进配置（只改外观字段，不动其它设置）。
pub fn apply_preset_to_settings(settings: &mut Settings, id: StyleId) {
    let values = preset_values(id);
    settings.theme = values.theme;
    settings.accent = values.accent;
    settings.radius = values.radius;
    settings.density = values.density;
}

/// 主题尚未安装时装一份默认主题（默认 = 「石墨高对比」）。
pub fn ensure_theme(cx: &mut App) {
    if !cx.has_global::<AppTheme>() {
        install(cx, AppTheme::from_settings(&Settings::default()));
    }
}

/// 切换明暗（返回切换后的模式）。
pub fn toggle_mode(cx: &mut App, settings: &mut Settings) -> ThemeMode {
    settings.theme = match settings.theme {
        ThemeMode::Light => ThemeMode::Dark,
        ThemeMode::Dark => ThemeMode::Light,
    };
    apply_theme(cx, settings);
    settings.theme
}

/// 写入业务全局，并把同一套令牌投影到 gpui-component 的 `Theme`。
fn install(cx: &mut App, theme: AppTheme) {
    let colors = component_colors(&theme);
    let radius_ctl = theme.metrics.radius_ctl;
    let radius = theme.metrics.radius;
    let mode = if theme.dark {
        KitThemeMode::Dark
    } else {
        KitThemeMode::Light
    };

    cx.set_global(theme);

    // 先切模式（会加载该模式的注册主题），再整体覆盖配色：
    // `Theme::update` 在模式未变时不会重新加载配置，我们的调色板才不会被冲掉。
    KitTheme::change(mode, None, cx);
    KitTheme::update(cx, |kit| {
        kit.colors = colors;
        kit.radius = radius_ctl;
        kit.radius_lg = radius;
        kit.window_radius = px(0.);
        // 框架的 `shadow` 只影响按钮的 `shadow_xs`；CSS 的 `.btn` 没有阴影，
        // 卡片阴影由 `Card` 按 `card_shadow` 显式绘制，所以这里一律关掉。
        kit.shadow = false;
        kit.font_size = px(font::SIZE);
        kit.mono_font_size = px(font::SIZE);
        kit.focus_ring = true;
    });
}

/// 把 [`AppTheme`] 投影成 gpui-component 的调色板。
///
/// 语义不对应的字段保持框架默认（图表色、基础色板等本应用用不到）。
fn component_colors(theme: &AppTheme) -> ThemeColor {
    let c = theme.colors;
    let accent = theme.accent;
    let accent_hover = theme.accent_hover;
    let on_accent = theme.on_accent;
    let text = c.text;
    let white = hex(0xffffff);

    // 框架的 `accent` / `accent_foreground` 是一对（选中行底色 + 其上的文字色），
    // 标题栏也用它画应用标记，所以这里给品牌强调色而不是浅灰悬停色。
    let mut colors = if theme.dark {
        *ThemeColor::dark()
    } else {
        *ThemeColor::light()
    };

    colors.background = c.bg;
    colors.foreground = text;
    colors.border = c.hairline;
    colors.input = c.hairline;
    colors.ring = theme.ring;
    colors.selection = accent.alpha(0.28);
    colors.caret = accent;

    colors.primary = accent;
    colors.primary_hover = accent_hover;
    colors.primary_active = accent_hover;
    colors.primary_foreground = on_accent;
    colors.button_primary = accent;
    colors.button_primary_hover = accent_hover;
    colors.button_primary_active = accent_hover;
    colors.button_primary_foreground = on_accent;

    colors.secondary = c.ctl;
    colors.secondary_hover = c.ctl_hover;
    colors.secondary_active = c.ctl_hover;
    colors.secondary_foreground = text;
    colors.button_secondary = c.ctl;
    colors.button_secondary_hover = c.ctl_hover;
    colors.button_secondary_active = c.ctl_hover;
    colors.button_secondary_foreground = text;

    colors.button = c.ctl;
    colors.button_hover = c.ctl_hover;
    colors.button_active = c.ctl_hover;
    colors.button_foreground = text;

    colors.muted = c.ctl;
    colors.muted_foreground = c.dim;

    colors.accent = accent;
    colors.accent_foreground = on_accent;

    colors.danger = c.err;
    colors.danger_hover = shade(c.err, if theme.dark { 1.15 } else { 0.88 });
    colors.danger_active = shade(c.err, if theme.dark { 1.15 } else { 0.88 });
    colors.danger_foreground = white;
    colors.button_danger = c.err;
    colors.button_danger_hover = colors.danger_hover;
    colors.button_danger_active = colors.danger_active;
    colors.button_danger_foreground = white;

    colors.success = c.ok;
    colors.success_hover = shade(c.ok, if theme.dark { 1.15 } else { 0.88 });
    colors.success_active = colors.success_hover;
    colors.success_foreground = white;
    colors.button_success = c.ok;
    colors.button_success_hover = colors.success_hover;
    colors.button_success_active = colors.success_active;
    colors.button_success_foreground = white;

    colors.warning = c.warn;
    colors.warning_hover = shade(c.warn, if theme.dark { 1.15 } else { 0.88 });
    colors.warning_active = colors.warning_hover;
    colors.warning_foreground = white;
    colors.button_warning = c.warn;
    colors.button_warning_hover = colors.warning_hover;
    colors.button_warning_active = colors.warning_active;
    colors.button_warning_foreground = white;

    colors.info = c.rx;
    colors.info_hover = shade(c.rx, if theme.dark { 1.15 } else { 0.88 });
    colors.info_active = colors.info_hover;
    colors.info_foreground = white;
    colors.button_info = c.rx;
    colors.button_info_hover = colors.info_hover;
    colors.button_info_active = colors.info_active;
    colors.button_info_foreground = white;

    colors.popover = c.panel;
    colors.popover_foreground = text;

    colors.list = c.panel;
    colors.list_hover = c.hover;
    colors.list_active = c.ctl;
    colors.list_active_border = accent;
    colors.list_even = c.panel_2;
    colors.list_head = c.panel_2;
    colors.list_highlight_foreground = accent;

    colors.sidebar = c.panel;
    colors.sidebar_foreground = text;
    colors.sidebar_border = c.hairline;
    colors.sidebar_accent = c.ctl;
    colors.sidebar_accent_foreground = text;
    colors.sidebar_primary = accent;
    colors.sidebar_primary_foreground = on_accent;

    colors.table = c.panel;
    colors.table_hover = c.hover;
    colors.table_active = c.ctl;
    colors.table_active_border = accent;
    colors.table_even = c.panel_2;
    colors.table_head = c.panel_2;
    colors.table_head_foreground = c.dim;
    colors.table_foot = c.panel_2;
    colors.table_foot_foreground = c.dim;
    colors.table_row_border = c.hairline;

    colors.title_bar = c.panel;
    colors.title_bar_border = c.hairline;
    colors.status_bar = c.panel;
    colors.status_bar_border = c.hairline;
    colors.window_border = c.hairline;
    colors.overlay = c.overlay;

    colors.accordion = c.panel;
    colors.group_box = c.panel;
    colors.group_box_foreground = text;
    colors.description_list_label = c.ctl;
    colors.description_list_label_foreground = c.dim;
    colors.skeleton = c.ctl;
    colors.progress_bar = c.ctl;

    colors.tab = c.panel;
    colors.tab_active = c.ctl;
    colors.tab_active_foreground = text;
    colors.tab_bar = c.panel;
    colors.tab_bar_segmented = c.ctl;
    colors.tab_foreground = c.dim;

    colors.switch = c.track;
    colors.switch_thumb = white;
    colors.slider_bar = c.track;
    colors.slider_thumb = accent;

    colors.scrollbar = Hsla::transparent_black();
    colors.scrollbar_thumb = c.track;
    colors.scrollbar_thumb_hover = c.dim_2;

    colors.drag_border = accent;
    colors.drop_target = theme.tint_tx;

    colors.link = accent;
    colors.link_hover = accent_hover;
    colors.link_active = accent_hover;

    colors
}
