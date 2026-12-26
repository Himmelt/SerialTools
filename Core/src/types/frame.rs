//! ???????????????????????????????

use serde::{Deserialize, Serialize};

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
