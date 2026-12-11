//! 发送端编码。
//!
//! `encoding_rs` 的 `encode()` 会把无法映射的字符写成 HTML 数字字符引用
//! （如 `&#20013;`），直接发出去等于把实体串当数据发走，所以这里逐字符回退成 `?`。

/// 发送端编码。ASCII 模式按 7-bit 处理，与接收侧「非 ASCII 显示为 ·」的口径一致。
pub(crate) fn encode_text_bytes(enc: &str, text: &str) -> Vec<u8> {
    if enc == "ascii" {
        return text
            .chars()
            .map(|c| if (c as u32) < 0x80 { c as u8 } else { b'?' })
            .collect();
    }
    let codec = match enc {
        "gbk" => encoding_rs::GBK,
        "big5" => encoding_rs::BIG5,
        "shift_jis" => encoding_rs::SHIFT_JIS,
        "utf-16le" => encoding_rs::UTF_16LE,
        _ => encoding_rs::UTF_8,
    };
    let (bytes, _, had_errors) = codec.encode(text);
    if !had_errors {
        return bytes.into_owned();
    }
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

#[tauri::command]
pub fn encode_text(text: String, enc: String) -> Vec<u8> {
    encode_text_bytes(&enc, &text)
}
