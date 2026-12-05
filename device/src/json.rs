//! 最小的 JSON 读写 —— ⛔ **不引任何库**。
//!
//! ## 为什么手写（三条，都验过）
//!
//! 1. 🧪 **crates.io 在这台机器上拉不动** —— `cargo` 报
//!    "download of config.json failed / transfer too slow: 30 秒 0 字节"。
//!    ⚠️ 而 `curl` 直连同一个域名**又通** ⇒ 它是**时好时坏**，
//!    这比"稳定不通"更糟：加了依赖，构建就会**时好时坏**。
//! 2. ⭐ `radxa_platform` **一个外部 crate 都没有**（每个成员只依赖 workspace 内的 path）。
//!    ⇒ 零依赖不是 `core` 的特例，是**整个仓库的屋子风格**。
//! 3. 它将来要**交叉编译到 aarch64** —— 少一个依赖，少一分 sysroot 的风险
//!    （上游 `core/Cargo.toml` 的注释写的就是这条）。
//!
//! ⭐ 和上游"手写 RFC 6455 握手（约 60 行，有 RFC 向量钉着）"是同一个判断。
//!
//! ## 覆盖范围（够用就好，⛔ 不做通用的）
//!
//! ✅ 标准 JSON 的值 · 转义（含 `\uXXXX` 与代理对）· 数字 · 嵌套 · 空白
//! ⛔ 不做：流式 SAX、超长数字的精度（一律 `f64`）、注释（JSON 本来就没有）
//!
//! ⚠️ **数字一律 f64** —— 对"工具参数"这个用途够了（速度/时长/开关）。

use std::fmt::Write as _;

/// 一个 JSON 值。
///
/// ⚠️ 对象用 `Vec<(String, Json)>` 而不是 `HashMap`：**保序**，
///    而且不用为了 `HashMap` 去碰 `std::collections` 之外的任何东西（也就没有哈希顺序的意外）。
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    /// 按 key 取一个成员（对象才有）。
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(items) => items.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }

    /// ⚠️ **类型不对就当没有**（返回 `None`）—— ⛔ 不猜、不转。
    /// 同 `core::port::ToolCall` 那条：类型不对不许瞎解释。
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Json::Num(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Json::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&[Json]> {
        match self {
            Json::Arr(a) => Some(a.as_slice()),
            _ => None,
        }
    }

    /// 取对象成员表（判据要数"有几个成员"时用）。
    pub fn as_obj(&self) -> Option<&[(String, Json)]> {
        match self {
            Json::Obj(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    /// 取值用的便捷构造（写测试和拼请求体时省事）。
    pub fn str(s: impl Into<String>) -> Json {
        Json::Str(s.into())
    }
    pub fn num(n: impl Into<f64>) -> Json {
        Json::Num(n.into())
    }
    pub fn obj(items: Vec<(&str, Json)>) -> Json {
        Json::Obj(items.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
    }
}

// ─────────────────────────── 写 ───────────────────────────

/// 写成一个 JSON 字符串。
pub fn write(v: &Json) -> String {
    let mut out = String::new();
    write_into(v, &mut out);
    out
}

fn write_into(v: &Json, out: &mut String) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(true) => out.push_str("true"),
        Json::Bool(false) => out.push_str("false"),
        // ⚠️ f64 的 Display：2.0 写成 "2"（合法 JSON，也让请求体干净）；
        //    ⛔ 不用 {:?} —— 那个可能给出科学计数法或多余精度。
        Json::Num(n) => {
            if n.is_finite() {
                let _ = write!(out, "{n}");
            } else {
                // ⛔ JSON 没有 nan/inf —— 写 null 而不是写一个别的解析器读不了的词
                out.push_str("null");
            }
        }
        Json::Str(s) => write_str(s, out),
        Json::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_into(item, out);
            }
            out.push(']');
        }
        Json::Obj(items) => {
            out.push('{');
            for (i, (k, item)) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_str(k, out);
                out.push(':');
                write_into(item, out);
            }
            out.push('}');
        }
    }
}

fn write_str(s: &str, out: &mut String) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            // ⚠️ 其余控制字符必须转义 —— 原样写出去是**非法 JSON**
            c if (c as u32) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", c as u32);
            }
            // ⭐ 中文等**照原样写**（UTF-8）—— 人看日志时读得懂，体积也更小
            c => out.push(c),
        }
    }
    out.push('"');
}

// ─────────────────────────── 读 ───────────────────────────

/// 解析一个 JSON 文本。
pub fn parse(text: &str) -> Result<Json, String> {
    let chars: Vec<char> = text.chars().collect();
    let mut p = Parser { s: &chars, i: 0 };
    p.ws();
    let v = p.value()?;
    p.ws();
    if p.i != p.s.len() {
        return Err(format!("第 {} 个字符之后还有多余内容", p.i));
    }
    Ok(v)
}

struct Parser<'a> {
    s: &'a [char],
    i: usize,
}

impl Parser<'_> {
    fn peek(&self) -> Option<char> {
        self.s.get(self.i).copied()
    }

    fn ws(&mut self) {
        while matches!(self.peek(), Some(' ' | '\t' | '\n' | '\r')) {
            self.i += 1;
        }
    }

    fn expect(&mut self, c: char) -> Result<(), String> {
        if self.peek() == Some(c) {
            self.i += 1;
            Ok(())
        } else {
            Err(format!("第 {} 个字符：想要 {c:?}，实际是 {:?}", self.i, self.peek()))
        }
    }

    fn lit(&mut self, word: &str) -> Result<(), String> {
        for c in word.chars() {
            self.expect(c)?;
        }
        Ok(())
    }

    fn value(&mut self) -> Result<Json, String> {
        match self.peek() {
            Some('{') => self.object(),
            Some('[') => self.array(),
            Some('"') => Ok(Json::Str(self.string()?)),
            Some('t') => self.lit("true").map(|_| Json::Bool(true)),
            Some('f') => self.lit("false").map(|_| Json::Bool(false)),
            Some('n') => self.lit("null").map(|_| Json::Null),
            Some(c) if c == '-' || c.is_ascii_digit() => self.number(),
            other => Err(format!("第 {} 个字符：不是 JSON 值的开头（{other:?}）", self.i)),
        }
    }

    fn object(&mut self) -> Result<Json, String> {
        self.expect('{')?;
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some('}') {
            self.i += 1;
            return Ok(Json::Obj(items));
        }
        loop {
            self.ws();
            let key = self.string()?;
            self.ws();
            self.expect(':')?;
            self.ws();
            let val = self.value()?;
            items.push((key, val));
            self.ws();
            match self.peek() {
                Some(',') => self.i += 1,
                Some('}') => {
                    self.i += 1;
                    return Ok(Json::Obj(items));
                }
                other => return Err(format!("第 {} 个字符：对象里想要 , 或 }}，实际是 {other:?}", self.i)),
            }
        }
    }

    fn array(&mut self) -> Result<Json, String> {
        self.expect('[')?;
        let mut items = Vec::new();
        self.ws();
        if self.peek() == Some(']') {
            self.i += 1;
            return Ok(Json::Arr(items));
        }
        loop {
            self.ws();
            items.push(self.value()?);
            self.ws();
            match self.peek() {
                Some(',') => self.i += 1,
                Some(']') => {
                    self.i += 1;
                    return Ok(Json::Arr(items));
                }
                other => return Err(format!("第 {} 个字符：数组里想要 , 或 ]，实际是 {other:?}", self.i)),
            }
        }
    }

    fn string(&mut self) -> Result<String, String> {
        self.expect('"')?;
        let mut out = String::new();
        loop {
            let c = self.peek().ok_or("字符串没有收尾的引号")?;
            self.i += 1;
            match c {
                '"' => return Ok(out),
                '\\' => {
                    let e = self.peek().ok_or("转义符后面没有东西")?;
                    self.i += 1;
                    match e {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        '/' => out.push('/'),
                        'b' => out.push('\u{08}'),
                        'f' => out.push('\u{0c}'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        'u' => out.push(self.unicode_escape()?),
                        other => return Err(format!("不认识的转义 \\{other}")),
                    }
                }
                // ⚠️ 裸控制字符在 JSON 里是非法的 —— 明确拒绝，⛔ 不放过
                c if (c as u32) < 0x20 => {
                    return Err(format!("字符串里有未转义的控制字符 U+{:04X}", c as u32));
                }
                c => out.push(c),
            }
        }
    }

    /// `\uXXXX`，含**代理对**（不对的话 emoji 会变成两个乱码字符）。
    fn unicode_escape(&mut self) -> Result<char, String> {
        let hi = self.hex4()?;
        // 高位代理：后面必须跟一个低位代理
        if (0xD800..0xDC00).contains(&hi) {
            self.expect('\\')?;
            self.expect('u')?;
            let lo = self.hex4()?;
            if !(0xDC00..0xE000).contains(&lo) {
                return Err(format!("高位代理 U+{hi:04X} 后面跟的不是低位代理"));
            }
            let c = 0x10000 + ((hi - 0xD800) << 10) + (lo - 0xDC00);
            return char::from_u32(c).ok_or_else(|| format!("拼不出字符 U+{c:04X}"));
        }
        char::from_u32(hi).ok_or_else(|| format!("不是合法字符 U+{hi:04X}"))
    }

    fn hex4(&mut self) -> Result<u32, String> {
        let mut v = 0u32;
        for _ in 0..4 {
            let c = self.peek().ok_or("\\u 后面不足 4 位")?;
            let d = c.to_digit(16).ok_or_else(|| format!("\\u 后面不是十六进制：{c:?}"))?;
            v = v * 16 + d;
            self.i += 1;
        }
        Ok(v)
    }

    fn number(&mut self) -> Result<Json, String> {
        let start = self.i;
        if self.peek() == Some('-') {
            self.i += 1;
        }
        while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
            self.i += 1;
        }
        if self.peek() == Some('.') {
            self.i += 1;
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.i += 1;
            }
        }
        if matches!(self.peek(), Some('e' | 'E')) {
            self.i += 1;
            if matches!(self.peek(), Some('+' | '-')) {
                self.i += 1;
            }
            while matches!(self.peek(), Some(c) if c.is_ascii_digit()) {
                self.i += 1;
            }
        }
        let text: String = self.s[start..self.i].iter().collect();
        text.parse::<f64>().map(Json::Num).map_err(|_| format!("不是合法数字：{text:?}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 读一个普通的对象() {
        let v = parse(r#"{"a": 1, "b": "x", "c": [true, null]}"#).unwrap();
        assert_eq!(v.get("a").and_then(Json::as_f64), Some(1.0));
        assert_eq!(v.get("b").and_then(Json::as_str), Some("x"));
        assert_eq!(v.get("c").and_then(Json::as_arr).map(<[Json]>::len), Some(2));
    }

    #[test]
    fn 中文和引号能原样进出() {
        let v = Json::obj(vec![("说", Json::str("他说：\"往前走两步\""))]);
        let text = write(&v);
        let back = parse(&text).unwrap();
        assert_eq!(back, v);
        // ⭐ 中文照原样写（不是 \u 转义）—— 日志里读得懂
        assert!(text.contains("往前走两步"), "实际写出：{text}");
    }

    #[test]
    fn 转义和代理对() {
        let v = parse(r#""a\nb\tc\\d\"e""#).unwrap();
        assert_eq!(v.as_str(), Some("a\nb\tc\\d\"e"));

        // emoji 走代理对 —— 拼错了会变成两个乱码字符
        let v = parse(r#""😀""#).unwrap();
        assert_eq!(v.as_str(), Some("\u{1F600}"));
    }

    #[test]
    fn 数字的各种写法() {
        assert_eq!(parse("-3").unwrap(), Json::Num(-3.0));
        assert_eq!(parse("0.5").unwrap(), Json::Num(0.5));
        assert_eq!(parse("1e3").unwrap(), Json::Num(1000.0));
        // ⭐ 整数写回去不带小数点
        assert_eq!(write(&Json::Num(2.0)), "2");
        assert_eq!(write(&Json::Num(0.5)), "0.5");
    }

    #[test]
    fn 控制字符写出去必须转义() {
        // ⛔ 原样写出去就是非法 JSON
        let text = write(&Json::str("a\u{01}b"));
        assert_eq!(text, "\"a\\u0001b\"");
        assert_eq!(parse(&text).unwrap().as_str(), Some("a\u{01}b"));
    }

    // ── 负向：坏输入必须被拒（⛔ 不是"大概能过"）──

    #[test]
    fn 坏输入要被拒() {
        for bad in [
            "{",
            "[1,",
            r#"{"a" 1}"#,
            r#"{"a": }"#,
            r#""没有收尾"#,
            "nul",
            "{} {}",
            "\"裸控制字符\u{01}\"",
            r#""\q""#,
            r#""\ud83d""#,
        ] {
            assert!(parse(bad).is_err(), "⛔ 这个竟然过了：{bad:?}");
        }
    }

    #[test]
    fn 类型不对就当没有_不猜() {
        let v = parse(r#"{"n": 1, "s": "x"}"#).unwrap();
        assert_eq!(v.get("n").and_then(Json::as_str), None, "⛔ 数字不该被当成字符串");
        assert_eq!(v.get("s").and_then(Json::as_f64), None, "⛔ 字符串不该被当成数字");
        assert_eq!(v.get("没有这个键"), None);
    }
}
