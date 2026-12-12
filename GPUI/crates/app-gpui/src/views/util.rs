//! 视图层纯函数：时间戳、HEX 解析、结尾符、发送项键、快捷键组合。
//!
//! 这些函数不依赖 GPUI 的渲染上下文（`combo_*` 只用到 `Keystroke` 这个纯数据类型），
//! 因此可以直接单测。行为与 `Tauri2/ui-react/src/utils.ts` 逐条对齐。

use std::time::{SystemTime, UNIX_EPOCH};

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

/// 严格解析 HEX：只允许空白 / 逗号 / 连字符 / `0x` 前缀。
///
/// 与 Tauri2 的 `parseHex` 一致：非法字符直接报错，避免把写错的字节悄悄发出去。
pub fn parse_hex(input: &str) -> Result<Vec<u8>, String> {
    let bytes = input.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c.is_ascii_whitespace() || c == ',' || c == '-' {
            i += 1;
            continue;
        }
        let mut digits = String::new();
        if c == '0' && i + 1 < bytes.len() && (bytes[i + 1] == b'x' || bytes[i + 1] == b'X') {
            i += 2;
            while i < bytes.len() && (bytes[i] as char).is_ascii_hexdigit() && digits.len() < 2 {
                digits.push(bytes[i] as char);
                i += 1;
            }
            if digits.is_empty() {
                return Err(format!("第 {i} 处 \"0x\" 后缺少十六进制数字"));
            }
        } else {
            while i < bytes.len() && (bytes[i] as char).is_ascii_hexdigit() && digits.len() < 2 {
                digits.push(bytes[i] as char);
                i += 1;
            }
        }
        if digits.is_empty() {
            return Err(format!(
                "含非法字符 \"{}\"，HEX 只允许 0-9 / A-F，可用空格或逗号分隔",
                bytes.get(i).map(|b| *b as char).unwrap_or(c)
            ));
        }
        if digits.len() == 1
            && bytes
                .get(i)
                .map(|b| (*b as char).is_ascii_hexdigit())
                .unwrap_or(false)
        {
            return Err(format!(
                "\"{}{}\" 不是合法的字节，HEX 每字节需两位",
                digits, bytes[i] as char
            ));
        }
        out.push(u8::from_str_radix(&digits, 16).map_err(|_| "HEX 解析失败".to_string())?);
    }
    Ok(out)
}

/// 字节 → `AA 55 0D 0A`。
pub fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 3);
    for (i, b) in bytes.iter().enumerate() {
        if i > 0 {
            out.push(' ');
        }
        out.push_str(&format!("{b:02X}"));
    }
    out
}

/// 配置里的结尾符写法（`\r\n`）→ 真正的字节。
pub fn eol_text(eol: &str) -> &'static str {
    match eol {
        "\\r\\n" => "\r\n",
        "\\n" => "\n",
        "\\r" => "\r",
        _ => "",
    }
}

/// 发送项的去重键：`H:AA 55||` / `T:AT+OK|\r\n`。
pub fn item_key(hex: bool, text: &str, eol: &str) -> String {
    format!("{}:{}|{}", if hex { 'H' } else { 'T' }, text, eol)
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
    parts.push(if key == " " { "Space".into() } else { key.to_string() });
    Some(parts.join("+"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_hex_accepts_common_separators() {
        assert_eq!(parse_hex("AA 55").unwrap(), vec![0xAA, 0x55]);
        assert_eq!(parse_hex("0x01,0x02").unwrap(), vec![1, 2]);
        assert_eq!(parse_hex("0a-0b\t0c").unwrap(), vec![10, 11, 12]);
        assert!(parse_hex("").unwrap().is_empty());
    }

    #[test]
    fn parse_hex_rejects_bad_input() {
        assert!(parse_hex("GG").is_err());
        assert!(parse_hex("0x").is_err());
        // 单个 nibble 后面还跟着数字：每字节必须两位
        assert!(parse_hex("123").is_err());
    }

    #[test]
    fn to_hex_is_uppercase_and_spaced() {
        assert_eq!(to_hex(&[0xaa, 0x0d, 0x0a]), "AA 0D 0A");
        assert_eq!(to_hex(&[]), "");
    }

    #[test]
    fn eol_text_maps_config_values() {
        assert_eq!(eol_text("\\r\\n"), "\r\n");
        assert_eq!(eol_text("\\n"), "\n");
        assert_eq!(eol_text("\\r"), "\r");
        assert_eq!(eol_text(""), "");
    }

    #[test]
    fn item_key_distinguishes_hex_and_eol() {
        assert_eq!(item_key(true, "AA", ""), "H:AA|");
        assert_eq!(item_key(false, "OK", "\\r\\n"), "T:OK|\\r\\n");
        assert_ne!(item_key(false, "OK", ""), item_key(false, "OK", "\\n"));
    }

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
