//! 视图层纯函数：时间戳、快捷键组合；HEX / 结尾符由 `serialtools_core::hex` 提供。
//!
//! 这些函数不依赖 GPUI 的渲染上下文（`combo_*` 只用到 `Keystroke` 这个纯数据类型），
//! 因此可以直接单测。行为与 `Tauri2/ui-react/src/utils.ts` 逐条对齐。

use std::time::{SystemTime, UNIX_EPOCH};

// HEX / 结尾符是纯逻辑，放在 core 里以便不依赖 GPUI 直接单测。
pub use serialtools_core::hex::{apply_newline, eol_text, item_key, parse_hex, to_hex};

/// 当前毫秒时间戳。
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 本地时间戳：`2026-12-12 17-30-12-123`。
///
/// 用于自动记录文件名与录制文件名（与 Tauri2 的 `nowStamp` 一致）。
pub fn now_stamp() -> String {
    jiff::ZonedDateTime::now()
        .strftime("%Y-%m-%d %H-%M-%S-%3f")
        .to_string()
}

/// 只取时分秒的短时间：`17:30:12`（历史发送列表用）。
pub fn fmt_clock(ms: u64, tz_offset_min: i32) -> String {
    let total = (ms as i64 + tz_offset_min as i64 * 60_000).rem_euclid(86_400_000);
    let h = total / 3_600_000;
    let m = (total / 60_000) % 60;
    let s = (total / 1_000) % 60;
    format!("{h:02}:{m:02}:{s:02}")
}

/// 时间戳（毫秒）→ 本地日期时间 `2026-12-12 17:30`（历史文件列表用）。
pub fn fmt_datetime(ms: u64) -> String {
    let Ok(ts) = jiff::Timestamp::from_millisecond(ms as i64) else {
        return String::new();
    };
    ts.to_zoned_datetime(jiff::tz::TimeZone::system())
        .strftime("%Y-%m-%d %H:%M")
        .to_string()
}

/// 快捷键按键名归一化：`Esc` / `Escape` 视为同一个键。
fn normalize_key(key: &str) -> String {
    match key.trim().to_ascii_lowercase().as_str() {
        "esc" | "escape" => "escape".into(),
        "space" | " " => " ".into(),
        "del" | "delete" => "delete".into(),
        "ins" | "insert" => "insert".into(),
        other => other.to_string(),
    }
}

/// 组合键拆成（修饰键, 主键）。
fn split_combo(combo: &str) -> (Vec<String>, String) {
    let parts: Vec<String> = combo
        .split('+')
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .collect();
    match parts.split_last() {
        Some((last, rest)) => (
            rest.iter().map(|s| s.to_ascii_lowercase()).collect(),
            normalize_key(last),
        ),
        None => (Vec::new(), String::new()),
    }
}

/// 按键是否命中配置里的组合，如 `Ctrl+N` / `Esc` / `Ctrl+\`。
pub fn combo_matches(keystroke: &gpui_kit::Keystroke, combo: &str) -> bool {
    let (mods, key) = split_combo(combo);
    if key.is_empty() {
        return false;
    }
    let has = |m: &str| mods.iter().any(|p| p == m);
    let m = keystroke.modifiers;
    if m.control != has("ctrl")
        || m.shift != has("shift")
        || m.alt != has("alt")
        || m.platform != (has("meta") || has("super") || has("win"))
    {
        return false;
    }
    normalize_key(&keystroke.key) == key
}

/// 从按键生成可保存的组合串；只按修饰键时返回 `None`。
pub fn combo_from_keystroke(keystroke: &gpui_kit::Keystroke) -> Option<String> {
    const MODIFIERS: [&str; 8] = [
        "control", "shift", "alt", "meta", "platform", "super", "win", "fn",
    ];
    let key = keystroke.key.as_str();
    if MODIFIERS.contains(&key.to_ascii_lowercase().as_str()) || key.is_empty() {
        return None;
    }
    let mut parts = Vec::new();
    if keystroke.modifiers.control {
        parts.push("Ctrl".to_string());
    }
    if keystroke.modifiers.alt {
        parts.push("Alt".to_string());
    }
    if keystroke.modifiers.shift {
        parts.push("Shift".to_string());
    }
    if keystroke.modifiers.platform {
        parts.push("Meta".to_string());
    }
    parts.push(if key == " " {
        "Space".into()
    } else {
        key.to_string()
    });
    Some(parts.join("+"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn combo_matches_modifiers_and_key() {
        let ks = gpui_kit::Keystroke {
            modifiers: gpui_kit::Modifiers {
                control: true,
                ..Default::default()
            },
            key: "n".into(),
            key_char: None,
        };
        assert!(combo_matches(&ks, "Ctrl+N"));
        assert!(!combo_matches(&ks, "Ctrl+Shift+N"));
        assert!(!combo_matches(&ks, "N"));
    }

    #[test]
    fn combo_from_keystroke_builds_sorted_combo() {
        let ks = gpui_kit::Keystroke {
            modifiers: gpui_kit::Modifiers {
                control: true,
                shift: true,
                ..Default::default()
            },
            key: "p".into(),
            key_char: None,
        };
        assert_eq!(combo_from_keystroke(&ks).as_deref(), Some("Ctrl+Shift+p"));
    }

    #[test]
    fn combo_from_keystroke_ignores_bare_modifier() {
        let ks = gpui_kit::Keystroke {
            modifiers: gpui_kit::Modifiers {
                control: true,
                ..Default::default()
            },
            key: "control".into(),
            key_char: None,
        };
        assert!(combo_from_keystroke(&ks).is_none());
    }

    #[test]
    fn fmt_clock_wraps_with_timezone() {
        assert_eq!(fmt_clock(0, 0), "00:00:00");
        assert_eq!(fmt_clock(0, 480), "08:00:00");
    }
}
