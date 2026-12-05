//! 最小的 HTTP/1.1 —— ⛔ **不引库**（同 `device/json.rs` 那三条理由）。
//!
//! ## 覆盖范围（够这一个页面用就行，⛔ 不做通用的）
//!
//! ✅ `GET` / `POST` · `Content-Length` 的请求体 · 表单解码 · 响应渲染 · HTML 转义
//! ⛔ **不做**：chunked · keep-alive（**一发一收就关**）· 压缩 · 多部分表单 · HTTPS
//!
//! ⚠️ **没有 HTTPS** —— 所以这个服务**只许听本机/局域网**，⛔ 别往公网放
//!    （同上游那条红线：网页是局域网明文，页脚自己写着）。
//!
//! ## ⭐ 为什么把解析写成**纯函数**
//!
//! `parse_request(&str) -> Result<Request, _>` 不碰 socket ——
//! 于是"畸形请求会不会把它搞崩""表单里的 `%` 会不会解错"这些**能在宿主机上单测**，
//! ⛔ 不用起服务、不用连网。同 `core` 那条：**判据要能在宿主机跑**。

/// 一个解析好的请求。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Request {
    pub method: String,
    pub path: String,
    pub body: String,
}

/// 一个要发回去的响应。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Response {
    pub status: u16,
    pub content_type: &'static str,
    pub body: String,
    /// 额外响应头（目前只为 303 的 `Location`）。
    pub extra: Vec<(String, String)>,
}

impl Response {
    pub fn html(status: u16, body: impl Into<String>) -> Self {
        Self { status, content_type: "text/html; charset=utf-8", body: body.into(), extra: Vec::new() }
    }
    pub fn text(status: u16, body: impl Into<String>) -> Self {
        Self { status, content_type: "text/plain; charset=utf-8", body: body.into(), extra: Vec::new() }
    }
    pub fn json(status: u16, body: impl Into<String>) -> Self {
        Self { status, content_type: "application/json; charset=utf-8", body: body.into(), extra: Vec::new() }
    }
    pub fn not_found() -> Self {
        Self::text(404, "没有这个页面\n")
    }
}

fn reason(status: u16) -> &'static str {
    match status {
        200 => "OK",
        303 => "See Other",
        400 => "Bad Request",
        404 => "Not Found",
        405 => "Method Not Allowed",
        500 => "Internal Server Error",
        _ => "OK",
    }
}

/// 渲染成能直接写进 socket 的字节。
pub fn render(res: &Response) -> Vec<u8> {
    let mut head = format!("HTTP/1.1 {} {}\r\n", res.status, reason(res.status));
    head.push_str(&format!("Content-Type: {}\r\n", res.content_type));
    // ⚠️ Content-Length 要的是**字节数**，⛔ 不是字符数 —— 中文一个字 3 字节。
    //    `String::len()` **本来就是字节数**（clippy 也盯着这一条），
    //    ⛔ 别"顺手"改成 `chars().count()`：那只在纯 ASCII 时恰好相等，
    //    中文一进来浏览器就会一直等/截断，而且**看起来像网络问题**。
    //    判据：`content_length_按字节算_不是字符数`。
    head.push_str(&format!("Content-Length: {}\r\n", res.body.len()));
    head.push_str("Connection: close\r\n");
    for (k, v) in &res.extra {
        head.push_str(&format!("{k}: {v}\r\n"));
    }
    head.push_str("\r\n");

    let mut out = head.into_bytes();
    out.extend_from_slice(res.body.as_bytes());
    out
}

/// 解析请求头 + 请求体。
///
/// ⚠️ 传进来的是**已经读全的**报文（头 + 体），读完的活是 `server.rs` 干的。
pub fn parse_request(raw: &str) -> Result<Request, String> {
    let (head, body) = match raw.split_once("\r\n\r\n") {
        Some((h, b)) => (h, b),
        // 容错：有些客户端（和我们的测试）用 \n
        None => match raw.split_once("\n\n") {
            Some((h, b)) => (h, b),
            None => (raw, ""),
        },
    };

    let mut lines = head.split('\n').map(|l| l.trim_end_matches('\r'));
    let first = lines.next().ok_or("空请求")?;
    let mut parts = first.split_whitespace();
    let method = parts.next().ok_or("没有方法")?.to_string();
    let path = parts.next().ok_or("没有路径")?.to_string();

    if method.is_empty() {
        return Err("方法为空".to_string());
    }

    // ⚠️ 路径带查询串时切掉（我们不用查询串，但别把它拼进路径里去匹配）
    let path = path.split('?').next().unwrap_or("").to_string();

    Ok(Request { method, path, body: body.to_string() })
}

/// 把读到的**头**（每行**带**行尾）和**体**拼成 [`parse_request`] 要的形状。
///
/// ⚠️⚠️ **这个函数是从一个真 bug 里长出来的**（2026-12-05 烟测抓到）：
///
/// > 头本身**已经以 `\r\n` 结尾**了，要是再拼一个 `"\r\n\r\n"`，
/// > 报文里就**多出一个空行** —— 于是体前面挂了个 `\r\n`。
/// > 症状很贼：**表单**取不到字段（400），而 **JSON** 那边没事
/// > —— 因为 JSON 解析会**跳过前导空白**。
/// > ⇒ 同一个 bug，**只在一半的路上现形**。
///
/// ⭐ 所以把它抽成纯函数：判据能直接盯住"体有没有被污染"，
///    ⛔ 不用起服务、不用连网。
pub fn assemble(head: &str, body: &[u8]) -> String {
    // ⚠️ 先去掉头尾部的空行（`\r\n` 和 `\n` 两种写法都吃掉），再**自己补**那一个空行。
    format!("{}\r\n\r\n{}", head.trim_end_matches(['\r', '\n']), String::from_utf8_lossy(body))
}

/// 从表单体里取一个字段（`a=1&b=2`）。
pub fn form_get(body: &str, key: &str) -> Option<String> {
    for pair in body.split('&') {
        let (k, v) = match pair.split_once('=') {
            Some(kv) => kv,
            None => (pair, ""),
        };
        if url_decode(k) == key {
            return Some(url_decode(v));
        }
    }
    None
}

/// `%E4%B8%AD` → `中`，`+` → 空格。
///
/// ⚠️ ⛔ **不 panic**：`%` 后面不是合法十六进制时**原样留着**（宁可显示成乱码，
///    也不要因为一个坏字节把整个服务搞崩）。
pub fn url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).ok();
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(b) => {
                        out.push(b);
                        i += 3;
                    }
                    None => {
                        out.push(b'%');
                        i += 1;
                    }
                }
            }
            b => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// ⛔ **别信用户输入** —— 它要拼进 HTML 里。
///
/// ⚠️ 不转义的话，用户在输入框里写一段 `<script>` 就能在这页面上执行。
///    虽然这服务只在本机，但"只在本机"不是不转义的理由
///    （同上游那条：**配置/输入里的东西不许直接当代码用**）。
pub fn html_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            c => out.push(c),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 解析一个_get() {
        let r = parse_request("GET /prompt HTTP/1.1\r\nHost: x\r\n\r\n").unwrap();
        assert_eq!(r.method, "GET");
        assert_eq!(r.path, "/prompt");
        assert_eq!(r.body, "");
    }

    #[test]
    fn 解析一个带体的_post() {
        let raw = "POST /chat HTTP/1.1\r\nContent-Length: 13\r\n\r\nmessage=hello";
        let r = parse_request(raw).unwrap();
        assert_eq!(r.method, "POST");
        assert_eq!(r.path, "/chat");
        assert_eq!(r.body, "message=hello");
    }

    #[test]
    fn 查询串不并进路径() {
        let r = parse_request("GET /?a=1 HTTP/1.1\r\n\r\n").unwrap();
        assert_eq!(r.path, "/");
    }

    #[test]
    fn 拼接不许在体前面多挂一个空行() {
        // ⭐ 这条就是那个真 bug 的判据（表单 400、JSON 却是好的那种）
        let head = "POST /chat HTTP/1.1\r\nContent-Length: 30\r\n";
        let raw = assemble(head, b"message=%E4%BD%A0%E5%A5%BD");

        let r = parse_request(&raw).unwrap();
        assert_eq!(r.body, "message=%E4%BD%A0%E5%A5%BD", "⛔ 体被污染了（前面挂了空行？）");
        assert_eq!(form_get(&r.body, "message").as_deref(), Some("你好"));
    }

    #[test]
    fn 拼接对_lf_结尾的客户端也好使() {
        let head = "POST /chat HTTP/1.1\nContent-Length: 3\n";
        let r = parse_request(&assemble(head, b"a=1")).unwrap();
        assert_eq!(r.body, "a=1");
    }

    #[test]
    fn 没有体的时候拼接也对() {
        let head = "GET / HTTP/1.1\r\nHost: x\r\n";
        let r = parse_request(&assemble(head, b"")).unwrap();
        assert_eq!(r.method, "GET");
        assert_eq!(r.body, "");
    }

    #[test]
    fn 畸形请求被拒_而不是崩掉() {
        assert!(parse_request("").is_err());
        assert!(parse_request("GET").is_err(), "只有方法没有路径");
    }

    #[test]
    fn 表单能取出中文和加号() {
        assert_eq!(form_get("message=%E4%BD%A0%E5%A5%BD", "message").as_deref(), Some("你好"));
        assert_eq!(form_get("message=a+b", "message").as_deref(), Some("a b"));
        assert_eq!(form_get("a=1&message=x", "message").as_deref(), Some("x"));
        assert_eq!(form_get("a=1", "message"), None);
    }

    #[test]
    fn 坏的百分号转义不许崩() {
        // ⛔ 宁可原样留着，也不要为一个坏字节把服务搞崩
        assert_eq!(url_decode("%"), "%");
        assert_eq!(url_decode("%zz"), "%zz");
        assert_eq!(url_decode("100%"), "100%");
    }

    #[test]
    fn 用户输入必须被转义() {
        // ⭐ 这条是安全判据：不转义 = 输入框里写 <script> 就能在这页面上跑
        let evil = "<script>alert(1)</script>";
        let safe = html_escape(evil);
        assert!(!safe.contains('<'), "⛔ 尖括号漏出去了：{safe}");
        assert!(safe.contains("&lt;script&gt;"));
        assert_eq!(html_escape("a&b"), "a&amp;b");
        assert_eq!(html_escape("\"x\""), "&quot;x&quot;");
    }

    #[test]
    fn content_length_按字节算_不是字符数() {
        let res = Response::text(200, "你好");   // 2 个字符、6 个字节
        let raw = String::from_utf8(render(&res)).unwrap();
        assert!(raw.contains("Content-Length: 6"), "实际：{raw}");
    }

    #[test]
    fn 响应头体之间有空行() {
        let raw = String::from_utf8(render(&Response::text(404, "x"))).unwrap();
        assert!(raw.starts_with("HTTP/1.1 404 Not Found\r\n"));
        assert!(raw.contains("\r\n\r\n"), "头和体之间必须有空行");
    }
}
