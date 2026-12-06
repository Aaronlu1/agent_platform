//! 最小的 base64 —— ⛔ **不引库**（同 `json.rs` 那三条理由）。
//!
//! ## 为什么这个零件**现在**就需要
//!
//! 多模态那两件事，两边都绕不开它：
//!
//! | 方向 | 用处 |
//! |---|---|
//! | **发出去** | 图片要变成 `data:image/png;base64,…` 塞进请求 |
//! | **收回来** | ⭐ TTS 的语音通常就是 base64 装在 JSON 里的，要解码才能存成 wav |
//!
//! ⚠️ 标准字母表（`+/`），**不是** URL 安全的那个 —— 我们塞在 JSON 字符串里，不需要 URL 安全。
//! ⛔ 不做：多行折行（RFC 2045 那种）· URL 安全变体。真需要时再加。

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

/// 编码。⛔ 不折行。
pub fn encode(data: &[u8]) -> String {
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;

        out.push(ALPHABET[(n >> 18) as usize & 63] as char);
        out.push(ALPHABET[(n >> 12) as usize & 63] as char);
        // ⚠️ 不够 3 个字节时补 `=` —— 补错了解码端就还原不回来
        out.push(if chunk.len() > 1 { ALPHABET[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { ALPHABET[n as usize & 63] as char } else { '=' });
    }
    out
}

/// 解码。
///
/// ⚠️ **宽容但不乱猜**：`=` 补位、空白字符都吃；
///    遇到**表里没有的字符**就明确报错（⛔ 不跳过、不当 0）——
///    悄悄跳过坏字符的症状是"音频解出来是噪声"，而**没人会怀疑到解码器头上**。
pub fn decode(text: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let mut acc: u32 = 0;
    let mut nbits = 0u32;

    for c in text.chars() {
        if c == '=' || c.is_whitespace() {
            continue;
        }
        let v = match c {
            'A'..='Z' => c as u32 - 'A' as u32,
            'a'..='z' => c as u32 - 'a' as u32 + 26,
            '0'..='9' => c as u32 - '0' as u32 + 52,
            '+' => 62,
            '/' => 63,
            other => return Err(format!("base64 里出现了不该有的字符 {other:?}")),
        };
        acc = (acc << 6) | v;
        nbits += 6;
        if nbits >= 8 {
            nbits -= 8;
            out.push((acc >> nbits) as u8);
            // 只留还没用掉的那几位，别让 acc 无限长大
            acc &= (1 << nbits) - 1;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 和_rfc_4648_的向量对得上() {
        // ⭐ 用标准向量钉住，不靠"我看着像"
        assert_eq!(encode(b""), "");
        assert_eq!(encode(b"f"), "Zg==");
        assert_eq!(encode(b"fo"), "Zm8=");
        assert_eq!(encode(b"foo"), "Zm9v");
        assert_eq!(encode(b"foob"), "Zm9vYg==");
        assert_eq!(encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(encode(b"foobar"), "Zm9vYmFy");
    }

    #[test]
    fn 能原样转一圈() {
        for case in [&b""[..], b"f", b"fo", b"foo", b"foob", b"fooba", b"foobar"] {
            let back = decode(&encode(case)).unwrap();
            assert_eq!(back, case, "转一圈对不上：{case:?}");
        }
    }

    #[test]
    fn 二进制也能转一圈() {
        // ⭐ 音频/图片是**任意字节**，不是文本 —— 这条要单独验
        let data: Vec<u8> = (0..=255u8).collect();
        assert_eq!(decode(&encode(&data)).unwrap(), data);
    }

    #[test]
    fn 中文也能转一圈() {
        let s = "往前走两步";
        assert_eq!(decode(&encode(s.as_bytes())).unwrap(), s.as_bytes());
    }

    #[test]
    fn 坏字符要报错_不许当零() {
        // ⛔ 悄悄跳过坏字符的症状是"音频解出来是噪声"，而没人会怀疑解码器
        assert!(decode("Zm9v!mFy").is_err());
        assert!(decode("中文").is_err());
    }

    #[test]
    fn 空白和补位都吃() {
        assert_eq!(decode("Zm9v\nYmFy").unwrap(), b"foobar");
        assert_eq!(decode("Zm9vYmFy==").unwrap(), b"foobar");
    }
}
