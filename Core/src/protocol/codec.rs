//! 收发两端的字符编码。
//!
//! 发送侧：不能把 `encoding_rs` 为无法映射的字符生成的 HTML 数字字符引用
//! （如 `&#20013;`）当数据发走，逐字符回退成 `?`。
//! 接收侧：与前端 `decodeBytes` 口径一致——`ascii` 模式按 7-bit 处理，
//! 非 ASCII 显示为 `·`；其余编码用 `encoding_rs` 解码，非法字节替换为 U+FFFD。

/// 归一化编码名：小写并去掉分隔符，`UTF-8` / `utf_8` / `utf8` 视为同一个。
fn key(enc: &str) -> String {
    enc.trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

fn lookup(enc: &str) -> Option<&'static encoding_rs::Encoding> {
    Some(match key(enc).as_str() {
        "utf8" => encoding_rs::UTF_8,
        "gbk" | "gb2312" | "cp936" | "ms936" => encoding_rs::GBK,
        "gb18030" => encoding_rs::GB18030,
        "big5" => encoding_rs::BIG5,
        "shiftjis" | "sjis" | "cp932" => encoding_rs::SHIFT_JIS,
        "euckr" => encoding_rs::EUC_KR,
        "utf16le" => encoding_rs::UTF_16LE,
        "utf16be" => encoding_rs::UTF_16BE,
        "iso88591" | "latin1" | "windows1252" => encoding_rs::WINDOWS_1252,
        "windows1251" => encoding_rs::WINDOWS_1251,
        "koi8r" => encoding_rs::KOI8_R,
        _ => return None,
    })
}

/// 该编码名是否受支持（`ascii` 单独处理）。
pub(crate) fn is_known_encoding(enc: &str) -> bool {
    key(enc) == "ascii" || lookup(enc).is_some()
}

/// 发送端编码。`ascii` 按 7-bit 处理，与接收侧「非 ASCII 显示为 ·」的口径一致。
///
/// UTF-16LE / UTF-16BE 手工编码：`encoding_rs` 里这两个编码是**只解码**的，
/// 调它的 `encode()` 实际输出的是 UTF-8（参照实现沿用了这个行为，属于缺陷），
/// 这里按 16-bit 码元逐个写出，保证「按 UTF-16LE 发送」真的发出 UTF-16LE。
pub(crate) fn encode_text_bytes(enc: &str, text: &str) -> Vec<u8> {
    let k = key(enc);
    if k == "ascii" {
        return text
            .chars()
            .map(|c| if (c as u32) < 0x80 { c as u8 } else { b'?' })
            .collect();
    }
    if k == "utf16le" || k == "utf16be" {
        let mut out = Vec::with_capacity(text.len() * 2);
        for unit in text.encode_utf16() {
            if k == "utf16le" {
                out.extend_from_slice(&unit.to_le_bytes());
            } else {
                out.extend_from_slice(&unit.to_be_bytes());
            }
        }
        return out;
    }
    let codec = lookup(enc).unwrap_or(encoding_rs::UTF_8);
    let (bytes, _, had_errors) = codec.encode(text);
    if !had_errors {
        return bytes.into_owned();
    }
    // 逐字符回退：无法映射的字符写成 '?'，绝不能变成 "&#NNNN;"
    let mut out = Vec::with_capacity(text.len());
    let mut tmp = [0u8; 4];
    for ch in text.chars() {
        let s = ch.encode_utf8(&mut tmp);
        let (b, _, err) = codec.encode(s);
        if err {
            out.push(b'?');
        } else {
            out.extend_from_slice(&b);
        }
    }
    out
}

/// 接收端解码。未知编码回退 UTF-8（与前端 `new TextDecoder(enc)` 失败时回退一致）。
pub(crate) fn decode_bytes(bytes: &[u8], enc: &str) -> String {
    if key(enc) == "ascii" {
        return bytes
            .iter()
            .map(|&b| if b < 0x80 { b as char } else { '·' })
            .collect();
    }
    let codec = lookup(enc).unwrap_or(encoding_rs::UTF_8);
    // 与浏览器 TextDecoder 默认行为一致：吃掉 BOM，非法序列替换为 U+FFFD
    codec.decode(bytes).0.into_owned()
}
