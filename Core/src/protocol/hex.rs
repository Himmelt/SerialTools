//! 发送侧 HEX 文本的解析与格式化。
//!
//! 纯逻辑、零 UI 依赖：发送区、预设、历史都走这里。
//! 语义与 Tauri2 `ui-react/src/utils.ts` 的 `parseHex` / `toHex` / `eolText` 一致，
//! 这样两个外壳对同一段输入会得到同样的字节。

/// 严格解析 HEX：只允许空白 / 逗号 / 连字符 / `0x` 前缀。
///
/// 与 Tauri2 的 `parseHex` 一致：非法字符直接报错，避免把写错的字节悄悄发出去。
/// 单个十六进制数字（如 `"A"`、`"123"` 末尾的 `3`）按一个字节处理，
/// 与参照实现相同——不做「奇数长度整串报错」的额外收紧。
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

/// 把文本里的换行（`\r\n` / `\n` / `\r`）统一换成配置里的换行符写法。
///
/// 发送框里敲出来的换行默认是 `\n`，串口设备往往要 `\r\n`；
/// 未知写法（或空串）原样返回，避免把换行悄悄吃掉。
pub fn apply_newline(text: &str, newline: &str) -> String {
    let nl = eol_text(newline);
    if nl.is_empty() || !text.contains(['\r', '\n']) {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\r' => {
                // `\r\n` 算一个换行
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push_str(nl);
            }
            '\n' => out.push_str(nl),
            other => out.push(other),
        }
    }
    out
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
        assert!(parse_hex("0x1G").is_err());
    }

    #[test]
    fn parse_hex_accepts_lone_nibble_like_tauri2() {
        // 参照实现 `parseHex` 对末尾单 nibble 不报错，按一个字节处理；
        // `"123"` → 0x12, 0x03，两端必须保持同一语义。
        assert_eq!(parse_hex("A").unwrap(), vec![0x0A]);
        assert_eq!(parse_hex("0xA").unwrap(), vec![0x0A]);
        assert_eq!(parse_hex("123").unwrap(), vec![0x12, 0x03]);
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
    fn apply_newline_normalizes_every_line_break_form() {
        assert_eq!(apply_newline("a\nb", "\\r\\n"), "a\r\nb");
        assert_eq!(apply_newline("a\r\nb", "\\n"), "a\nb");
        assert_eq!(apply_newline("a\rb", "\\r"), "a\rb");
        // `\r\n` 只算一个换行，不会变成两个
        assert_eq!(apply_newline("a\r\nb", "\\r\\n"), "a\r\nb");
        // 没有换行 / 未知写法：原样返回
        assert_eq!(apply_newline("ab", "\\r\\n"), "ab");
        assert_eq!(apply_newline("a\nb", ""), "a\nb");
    }
}
