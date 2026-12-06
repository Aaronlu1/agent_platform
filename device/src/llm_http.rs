//! 真 LLM 客户端：**OpenAI 兼容 + 流式**。
//!
//! ## ⭐ 传输层为什么是 `curl`（两条都验过）
//!
//! 1. ⛔ **Rust std 没有 TLS**（只有 `TcpStream`）—— 纯 std 发不出 `https://`
//! 2. ⛔ **crates.io 拉不动**（🧪 `cargo` 报"30 秒 0 字节"，而 `curl` 直连同一域名**又通**
//!    ⇒ 时好时坏，加了依赖就是**构建时好时坏**）
//!
//! ⇒ 借 `curl` 当传输层。⭐ **这不是新发明，是照抄你们的既有做法**：
//!   `radxa_platform` 的 `device` 也是**调外部命令**（`stty`），
//!   而且他们的注释明说了「**调外部命令，不算依赖**」。
//!
//! ## ⛔ 密钥不许进 `argv`
//!
//! `ps` 看得见命令行 —— 所以：
//! - 密钥走 **curl 的配置文件**（`--config`），不进 `argv`
//! - 请求体走**文件**（`--data-binary @…`），不进 `argv`
//! - 那个临时目录 `0700`、里面两个文件 `0600`，用完就删
//!
//! ⭐ 这一条对着 [02-密钥与安全](../../../cmemory/02-密钥与安全.md) 那三条红线写。

use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use brain_core::port::{Llm, LlmOutcome, Msg, Role, ToolCall, ToolSpec, Value};

use crate::json::{self, Json};

/// 各地的 **OpenAI 兼容**端点（🧪 官方 Base URL 总览，2026-12-05 核）。
///
/// ⚠️⚠️ **API Key 是分地域的** —— 官方原文：「**各地域的 API Key 不同**」。
///     北京拿的 key 配新加坡的 URL = **401**。
pub const BASE_URL_CN_BEIJING: &str = "https://dashscope.aliyuncs.com/compatible-mode/v1";
pub const BASE_URL_SINGAPORE: &str = "https://dashscope-intl.aliyuncs.com/compatible-mode/v1";
pub const BASE_URL_US_EAST: &str = "https://dashscope-us.aliyuncs.com/compatible-mode/v1";

/// **千问AI平台**（`platform.qianwenai.com`）的 OpenAI 兼容端点。
///
/// ⚠️ 它和**阿里云百炼**（`bailian.console.aliyun.com`）**不是一个控制台** ——
///    🧪 2026-12-05 实测：`sk-ws-` 开头的 key 是**千问AI平台**发的。
///    两个端点用同一把 key 都能过鉴权（都架在阿里云上），但
///    **充值 / 实名认证 / 免费额度要去 key 的娘家那个控制台办**。
///    ⇒ 别拿 A 平台的 key 去 B 平台充值，充了也用不上。
pub const BASE_URL_QIANWEN_PLATFORM: &str = "https://maas.qianwenaiapi.com/compatible-mode/v1";

/// 默认模型。
///
/// ⚠️ 只是个**能被环境变量盖掉的**默认值 —— 各平台的模型目录不一样
/// （🧪 千问AI平台的目录里有 `qwen3.8-flash` / `qwen3.8-max` 这些名字）。
pub const DEFAULT_MODEL: &str = "qwen-plus";

/// 客户端配置。
#[derive(Debug, Clone)]
pub struct Config {
    pub base_url: String,
    pub model: String,
    /// ⛔ **只记变量名，不记值** —— 值从环境读。
    pub key_env: String,
    pub temperature: f64,
    pub max_tokens: u32,
}

impl Config {
    /// 阿里云百炼（北京）的默认值。
    pub fn dashscope(model: impl Into<String>) -> Self {
        Self {
            base_url: BASE_URL_CN_BEIJING.to_string(),
            model: model.into(),
            key_env: "DASHSCOPE_API_KEY".to_string(),
            temperature: 0.7,
            max_tokens: 1024,
        }
    }

    pub fn endpoint(&self) -> String {
        format!("{}/chat/completions", self.base_url.trim_end_matches('/'))
    }
}

// ─────────────────────────── 传输层 ───────────────────────────

/// 发一个 POST，把响应**按行**交回来。
///
/// ⭐ **抽成 trait 是为了可测**：测试塞一个"重放录制好的 SSE"的实现进去，
///    于是整个客户端**不联网、不用密钥**就能验（同 `fake` 那个路子）。
///
/// ⚠️ 名字是 `post_lines` 不是 `post_sse` —— 因为它**不止给 SSE 用**：
///    `examples/measure.rs` 拿它打**任意**端点和**任意**请求体
///    （量 TTS、量图片输入那些都靠它）。⛔ 它只管"发出去、把回来的行给我"。
pub trait Transport {
    fn post_lines(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: &str,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<(), String>;

    /// GET 下来整块字节。
    ///
    /// ⚠️ 它是给**预签名 URL** 用的（TTS 回来那个）：那种 URL **自带签名、不需要鉴权**。
    /// ⛔ 但那个 URL **本身就是凭据** —— 实现里**不许把它放进 `argv`**
    ///    （`ps` 看得见），走 0600 的配置文件、用完即删。
    ///    ⭐ 这条纪律**不分 GET / POST**。
    ///
    /// ⚠️ 当初它是 `tts.rs` 里一个自由函数 —— 🧪 写判据时才发现**测试拦不住它**
    ///    （它会真去起 curl）。搬进 trait 之后，测试塞一个假传输就拦住了。
    fn get(&self, url: &str) -> Result<Vec<u8>, String>;
}

/// 真传输：`curl`。
#[derive(Debug, Clone)]
pub struct CurlTransport {
    pub curl: String,
    pub timeout_s: u32,
}

impl Default for CurlTransport {
    fn default() -> Self {
        Self { curl: "curl".to_string(), timeout_s: 120 }
    }
}

impl Transport for CurlTransport {
    fn post_lines(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: &str,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        let dir = scratch_dir()?;
        let result = self.run_in(&dir, url, headers, body, on_line);
        // ⚠️ 无论成败都清掉（里面可能有密钥）
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt;

        let dir = scratch_dir()?;
        let conf = dir.join("get.conf");
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&conf)
            .map_err(|e| format!("写不了 {}：{e}", conf.display()))?;
        let body = format!("silent\nshow-error\nmax-time = {}\nurl = \"{}\"\n", self.timeout_s, conf_escape(url));
        f.write_all(body.as_bytes()).map_err(|e| format!("写配置失败：{e}"))?;
        drop(f);

        let out = std::process::Command::new(&self.curl).arg("--config").arg(&conf).output();
        // ⚠️ 无论成败都清掉（URL 里有签名）
        let _ = std::fs::remove_dir_all(&dir);

        let out = out.map_err(|e| format!("起不了 curl：{e}"))?;
        if !out.status.success() {
            return Err(format!("下载失败：{}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(out.stdout)
    }
}

impl CurlTransport {
    fn run_in(
        &self,
        dir: &Path,
        url: &str,
        headers: &[(&str, String)],
        body: &str,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        let body_path = dir.join("body.json");
        let conf_path = dir.join("curl.conf");
        write_private(&body_path, body)?;

        // ⚠️ 密钥在这个文件里，不在 argv 里。
        let mut conf = String::new();
        conf.push_str(&format!("url = \"{}\"\n", conf_escape(url)));
        conf.push_str(&format!("data-binary = \"@{}\"\n", body_path.display()));
        conf.push_str("request = \"POST\"\n");
        conf.push_str("silent\nshow-error\nno-buffer\nfail-with-body\n");
        conf.push_str(&format!("max-time = {}\n", self.timeout_s));
        for (k, v) in headers {
            conf.push_str(&format!("header = \"{}: {}\"\n", conf_escape(k), conf_escape(v)));
        }
        write_private(&conf_path, &conf)?;

        let mut child = Command::new(&self.curl)
            .arg("--config")
            .arg(&conf_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("起不了 curl（{}）：{e}", self.curl))?;

        // 流式：一边到一边交出去，⛔ 不攒完再处理
        if let Some(stdout) = child.stdout.take() {
            for line in BufReader::new(stdout).lines() {
                let line = line.map_err(|e| format!("读 curl 输出失败：{e}"))?;
                on_line(&line);
            }
        }

        let out = child.wait_with_output().map_err(|e| format!("等 curl 失败：{e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "curl 退出码 {}：{}",
                out.status.code().unwrap_or(-1),
                err.trim()
            ));
        }
        Ok(())
    }
}

/// 一个只有自己能进的临时目录（`0700`）。
fn scratch_dir() -> Result<PathBuf, String> {
    use std::os::unix::fs::DirBuilderExt;
    let base = std::env::temp_dir();
    for n in 0..100 {
        let p = base.join(format!("agentd-{}-{}", std::process::id(), n));
        match std::fs::DirBuilder::new().mode(0o700).create(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("建不了临时目录 {}：{e}", p.display())),
        }
    }
    Err("临时目录名字用完了".to_string())
}

/// 写一个 `0600` 的文件（里面有密钥，⛔ 不许别人读）。
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("写不了 {}：{e}", path.display()))?;
    f.write_all(text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", path.display()))
}

/// curl 配置文件的值要转义 `\` 和 `"`。
fn conf_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 读一个环境变量。⚠️ **空串不算"设了"** —— 否则 `export LLM_MODEL=` 会把模型名清空。
fn env_or_none(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(v) if !v.trim().is_empty() => Some(v.trim().to_string()),
        _ => None,
    }
}

/// ⛔ **把响应里的预签名 URL 抹掉再打印。**
///
/// ## 为什么这不是"过度小心"
///
/// 🧪 2026-12-06 实测：TTS 回来的是这么一个东西 ——
///
/// ```text
/// "url":"http://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/…/xxx.wav\
///         ?Expires=…&OSSAccessKeyId=…&Signature=…"
/// ```
///
/// ⚠️ 那个 URL **本身就是凭据**：谁拿到它，谁就能下那个文件（在过期之前）。
/// ⛔ 打进终端、贴进聊天、存进日志 —— 每一样都是泄露。
///
/// ⭐ 所以**打印响应体走过这里**：只把查询串换掉，路径留着
///    （路径能看出"是哪个桶、哪个文件"，那部分不是秘密）。
///
/// ⚠️ 这是**粗粒度**的：它把所有 `http(s)://…?…` 的查询串都抹了。
///    宁可多抹一点，也不要漏掉一个签名。
pub fn redact(text: &str) -> String {
    const MARK: &str = "?<查询串已隐去：里面有签名，那是凭据>";
    let mut out = String::with_capacity(text.len() + 16);
    for line in text.lines() {
        let url_at = line.find("https://").or_else(|| line.find("http://"));
        match url_at.and_then(|u| line[u..].find('?').map(|q| u + q)) {
            Some(q) => {
                let tail = &line[q + 1..];
                // 查询串到引号（JSON 里）或行尾为止
                let end = tail.find('"').unwrap_or(tail.len());
                out.push_str(&line[..q]);
                out.push_str(MARK);
                out.push_str(&tail[end..]);
            }
            None => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

// ─────────────────────────── 客户端 ───────────────────────────

/// 真客户端。⭐ `Debug` 是手写的 —— **不许把 key 打出来**。
pub struct LlmHttp<T: Transport> {
    cfg: Config,
    transport: T,
    key: String,
}

impl<T: Transport> std::fmt::Debug for LlmHttp<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("LlmHttp")
            .field("base_url", &self.cfg.base_url)
            .field("model", &self.cfg.model)
            .field("key", &"<已隐去>")
            .finish()
    }
}

impl<T: Transport> LlmHttp<T> {
    pub fn new(cfg: Config, transport: T, key: impl Into<String>) -> Self {
        Self { cfg, transport, key: key.into() }
    }

    /// ⭐ **生产入口**：密钥从**环境变量**读 —— ⛔ 不进代码、不进仓库、不进日志。
    ///
    /// ⭐ **三样都能被环境变量盖掉**（换平台 / 换模型**不用改代码重编**）：
    ///
    /// | 变量 | 盖掉什么 | 什么时候要改 |
    /// |---|---|---|
    /// | `LLM_BASE_URL` | 端点（默认百炼北京） | ⚠️ key 是**千问AI平台**发的时（见 [`BASE_URL_QIANWEN_PLATFORM`]） |
    /// | `LLM_MODEL` | 模型（默认 [`DEFAULT_MODEL`]） | 换模型试效果时 |
    /// | `LLM_KEY_ENV` | 从**哪个变量名**读密钥 | 想用别的变量名时 |
    pub fn from_env(transport: T) -> Result<Self, String> {
        let mut cfg = Config::dashscope(DEFAULT_MODEL);
        if let Some(v) = env_or_none("LLM_BASE_URL") {
            cfg.base_url = v;
        }
        if let Some(v) = env_or_none("LLM_MODEL") {
            cfg.model = v;
        }
        if let Some(v) = env_or_none("LLM_KEY_ENV") {
            cfg.key_env = v;
        }

        let key = std::env::var(&cfg.key_env)
            .map_err(|_| format!("环境变量 {} 没设（⛔ 密钥不许写进代码）", cfg.key_env))?;
        if key.trim().is_empty() {
            return Err(format!("环境变量 {} 是空的", cfg.key_env));
        }
        Ok(Self::new(cfg, transport, key))
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    /// 拼请求体。⚠️ 单独一个方法 —— 判据要能**只看它**，不用联网。
    pub fn body_json(&self, msgs: &[Msg], tools: &[ToolSpec]) -> String {
        let mut items: Vec<(String, Json)> = vec![
            ("model".to_string(), Json::str(self.cfg.model.clone())),
            ("messages".to_string(), Json::Arr(msgs.iter().map(msg_json).collect())),
            ("stream".to_string(), Json::Bool(true)),
            ("temperature".to_string(), Json::Num(self.cfg.temperature)),
            ("max_tokens".to_string(), Json::Num(f64::from(self.cfg.max_tokens))),
        ];
        if !tools.is_empty() {
            items.push(("tools".to_string(), Json::Arr(tools.iter().map(tool_json).collect())));
        }
        json::write(&Json::Obj(items))
    }
}

impl<T: Transport> Llm for LlmHttp<T> {
    fn chat(&mut self, msgs: &[Msg], tools: &[ToolSpec]) -> Result<LlmOutcome, String> {
        let body = self.body_json(msgs, tools);
        let headers: Vec<(&str, String)> = vec![
            ("Content-Type", "application/json".to_string()),
            ("Accept", "text/event-stream".to_string()),
            ("Authorization", format!("Bearer {}", self.key)),
        ];

        let mut out = StreamAccum::default();
        let url = self.cfg.endpoint();

        // ⚠️ 非 `data:` 的行**一般是出错时的响应体** —— 攒着，
        //    出错时要把它**带上**。⛔ 只报个 "403" 等于把最有用的信息丢了。
        let mut raw = String::new();
        let posted = {
            let mut on_line = |line: &str| {
                if line.trim_start().starts_with("data:") {
                    out.push_line(line);
                } else {
                    let t = line.trim();
                    // ⛔ 封顶：出错的响应体可能很长（或者干脆是别的什么东西）
                    if !t.is_empty() && raw.len() < RAW_MAX {
                        raw.push_str(t);
                        raw.push('\n');
                    }
                }
            };
            self.transport.post_lines(&url, &headers, &body, &mut on_line)
        };

        match posted {
            Ok(()) => out.finish(),
            Err(why) => {
                let said = raw.trim();
                if said.is_empty() {
                    Err(why)
                } else {
                    Err(format!("{why}\n服务端说：{said}"))
                }
            }
        }
    }
}

/// 出错时最多带多少字节的响应体（够看清楚了，⛔ 别把内存撑爆）。
const RAW_MAX: usize = 600;

// ─────────────────────────── SSE 解析 ───────────────────────────

/// 一趟流水的累加器。
///
/// ⚠️ 它**只管把碎片拼起来**，不做任何业务判断 —— 判断（合法不合法）在 `core` 的安全门。
#[derive(Debug, Default)]
struct StreamAccum {
    text: String,
    calls: std::collections::BTreeMap<usize, PartialCall>,
    error: Option<String>,
    done: bool,
}

#[derive(Debug, Default)]
struct PartialCall {
    id: String,
    name: String,
    args: String,
}

impl StreamAccum {
    fn push_line(&mut self, line: &str) {
        let line = line.trim();
        let Some(payload) = line.strip_prefix("data:") else {
            // ⚠️ 非 data: 的行不是协议的一部分（空行、或出错时的响应体）——
            //    出错那条路 curl 会退非零，信息在 stderr 里，这里不猜。
            return;
        };
        let payload = payload.trim();
        if payload == "[DONE]" {
            self.done = true;
            return;
        }
        if payload.is_empty() {
            return;
        }
        let Ok(v) = json::parse(payload) else {
            // ⚠️ 单行坏了**不整趟失败** —— 流式里丢一行比崩掉好（上游那条：容忍漏读）
            return;
        };
        if let Some(err) = v.get("error") {
            self.error = Some(err.get("message").and_then(Json::as_str).unwrap_or("未知错误").to_string());
            return;
        }
        let Some(choice) = v.get("choices").and_then(Json::as_arr).and_then(|a| a.first()) else {
            return;
        };
        let Some(delta) = choice.get("delta") else { return };

        if let Some(c) = delta.get("content").and_then(Json::as_str) {
            self.text.push_str(c);
        }
        // ⭐ 工具调用是**碎着来的**：靠 `index` 认领，`arguments` 一段段拼
        if let Some(arr) = delta.get("tool_calls").and_then(Json::as_arr) {
            for piece in arr {
                let idx = piece.get("index").and_then(Json::as_f64).unwrap_or(0.0) as usize;
                let slot = self.calls.entry(idx).or_default();
                if let Some(id) = piece.get("id").and_then(Json::as_str) {
                    slot.id = id.to_string();
                }
                if let Some(f) = piece.get("function") {
                    if let Some(n) = f.get("name").and_then(Json::as_str) {
                        slot.name.push_str(n);
                    }
                    if let Some(a) = f.get("arguments").and_then(Json::as_str) {
                        slot.args.push_str(a);
                    }
                }
            }
        }
    }

    fn finish(self) -> Result<LlmOutcome, String> {
        if let Some(e) = self.error {
            return Err(format!("模型那边报错：{e}"));
        }
        let mut calls = Vec::new();
        for (_, p) in self.calls {
            if p.name.is_empty() {
                continue;
            }
            calls.push(ToolCall {
                id: if p.id.is_empty() { "call_0".to_string() } else { p.id },
                name: p.name,
                args: args_of(&p.args)?,
            });
        }
        Ok(LlmOutcome { text: self.text, calls })
    }
}

/// 把模型给的参数 JSON 变成 `core` 的参数表。
fn args_of(text: &str) -> Result<Vec<(String, Value)>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new()); // 不带参数的工具是合法的
    }
    let v = json::parse(text).map_err(|e| format!("工具参数不是合法 JSON：{e}"))?;
    let Json::Obj(items) = v else {
        return Err("工具参数应该是一个对象".to_string());
    };
    Ok(items.into_iter().filter_map(|(k, v)| value_of(v).map(|val| (k, val))).collect())
}

/// JSON → `core::port::Value`。
fn value_of(v: Json) -> Option<Value> {
    match v {
        Json::Num(n) => Some(Value::Num(n)),
        Json::Str(s) => Some(Value::Str(s)),
        Json::Bool(b) => Some(Value::Bool(b)),
        // ⚠️ core 的 Value **故意只有这三种**。数组/对象在这儿**丢掉**。
        //    ⚠️ 将来真要传数组（比如动作序列的 steps），得**先扩 core 的 Value** ——
        //    ⛔ 不是在实现里塞个私货绕过去。
        Json::Null | Json::Arr(_) | Json::Obj(_) => None,
    }
}

// ─────────────────────────── 消息 / 工具 → JSON ───────────────────────────

fn role_str(r: Role) -> &'static str {
    match r {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

fn msg_json(m: &Msg) -> Json {
    let mut items: Vec<(String, Json)> = vec![
        ("role".to_string(), Json::str(role_str(m.role))),
        ("content".to_string(), Json::str(m.text.clone())),
    ];
    // ⭐ 助手那一轮要调的工具 —— 必须带着，后面的 tool 结果要**指回它**
    if !m.tool_calls.is_empty() {
        items.push(("tool_calls".to_string(), Json::Arr(m.tool_calls.iter().map(call_json).collect())));
    }
    if let Some(id) = &m.tool_call_id {
        items.push(("tool_call_id".to_string(), Json::str(id.clone())));
    }
    Json::Obj(items)
}

fn call_json(c: &ToolCall) -> Json {
    Json::Obj(vec![
        ("id".to_string(), Json::str(c.id.clone())),
        ("type".to_string(), Json::str("function")),
        (
            "function".to_string(),
            Json::Obj(vec![
                ("name".to_string(), Json::str(c.name.clone())),
                ("arguments".to_string(), Json::str(json::write(&Json::Obj(c.args.iter().map(|(k, v)| (k.clone(), value_json(v))).collect())))),
            ]),
        ),
    ])
}

fn value_json(v: &Value) -> Json {
    match v {
        Value::Num(n) => Json::Num(*n),
        Value::Str(s) => Json::str(s.clone()),
        Value::Bool(b) => Json::Bool(*b),
    }
}

/// ⭐ **工具 → JSON Schema**。
///
/// ⚠️ 参数**全部来自 `core` 的那张参数表** —— 这边⛔ 一个字段都不自己编。
///    这正是"schema 和校验同一份来源"（见 `core::tools` 的注释）：
///    在这里另写一份，就会和校验**慢慢漂开**。
fn tool_json(t: &ToolSpec) -> Json {
    let mut props: Vec<(String, Json)> = Vec::new();
    let mut required: Vec<Json> = Vec::new();
    for p in t.params {
        props.push((p.name.to_string(), param_json(p)));
        if p.required {
            required.push(Json::str(p.name));
        }
    }
    Json::Obj(vec![
        ("type".to_string(), Json::str("function")),
        (
            "function".to_string(),
            Json::Obj(vec![
                ("name".to_string(), Json::str(t.name)),
                ("description".to_string(), Json::str(t.desc)),
                (
                    "parameters".to_string(),
                    Json::Obj(vec![
                        ("type".to_string(), Json::str("object")),
                        ("properties".to_string(), Json::Obj(props)),
                        ("required".to_string(), Json::Arr(required)),
                        // ⭐ 和 `ToolSpec::check` 里"不认识的参数要拒"**对上** ——
                        //    两边说的是同一件事，别只改一边。
                        ("additionalProperties".to_string(), Json::Bool(false)),
                    ]),
                ),
            ]),
        ),
    ])
}

fn param_json(p: &brain_core::port::Param) -> Json {
    let mut items: Vec<(String, Json)> = vec![("description".to_string(), Json::str(p.desc))];
    match p.kind {
        brain_core::port::ParamKind::Num { min, max } => {
            items.push(("type".to_string(), Json::str("number")));
            items.push(("minimum".to_string(), Json::Num(min)));
            items.push(("maximum".to_string(), Json::Num(max)));
        }
        brain_core::port::ParamKind::Pick(list) => {
            items.push(("type".to_string(), Json::str("string")));
            items.push(("enum".to_string(), Json::Arr(list.iter().map(|s| Json::str(*s)).collect())));
        }
        // ⚠️ 自由文本**照样要声明**（不给 `type` 的话有些模型会瞎猜参数形状）；
        //    而 `minLength: 1` 和 `check` 里"空的要拒"**对上**。
        brain_core::port::ParamKind::Text => {
            items.push(("type".to_string(), Json::str("string")));
            items.push(("minLength".to_string(), Json::Num(1.0)));
        }
    }
    Json::Obj(items)
}

// ─────────────────────────── 判据（不联网、不用密钥）───────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// 重放录制好的 SSE —— ⭐ 整个客户端**不联网**就能验。
    #[derive(Default)]
    struct Replay {
        lines: Vec<String>,
        seen_body: RefCell<String>,
        seen_headers: RefCell<Vec<(String, String)>>,
        fail: Option<String>,
    }

    impl Replay {
        fn of(lines: &[&str]) -> Self {
            Self { lines: lines.iter().map(|s| s.to_string()).collect(), ..Self::default() }
        }
    }

    impl Transport for Replay {
        fn get(&self, _url: &str) -> Result<Vec<u8>, String> {
            Err("重放传输不下载".to_string())
        }

        fn post_lines(
            &self,
            _url: &str,
            headers: &[(&str, String)],
            body: &str,
            on_line: &mut dyn FnMut(&str),
        ) -> Result<(), String> {
            *self.seen_body.borrow_mut() = body.to_string();
            *self.seen_headers.borrow_mut() =
                headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
            for l in &self.lines {
                on_line(l);
            }
            match &self.fail {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            }
        }
    }

    fn client(lines: &[&str]) -> LlmHttp<Replay> {
        LlmHttp::new(Config::dashscope("qwen-plus"), Replay::of(lines), "sk-测试用的假钥匙")
    }

    /// 一段录制下来的流：先说半句、再**碎着**给一个工具调用。
    fn recorded() -> Vec<&'static str> {
        vec![
            r#"data: {"choices":[{"delta":{"role":"assistant","content":""}}]}"#,
            r#"data: {"choices":[{"delta":{"content":"好嘞，"}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"call_abc","type":"function","function":{"name":"robot_walk","arguments":""}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"{\"vx\":0.5,"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"function":{"arguments":"\"seconds\":2}"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{},"finish_reason":"tool_calls"}]}"#,
            "",
            "data: [DONE]",
        ]
    }

    #[test]
    fn 碎着来的工具调用能拼回来() {
        let mut c = client(&recorded());
        let out = c.chat(&[Msg::user("往前走两步")], &[]).unwrap();

        assert_eq!(out.text, "好嘞，");
        assert_eq!(out.calls.len(), 1);
        assert_eq!(out.calls[0].id, "call_abc");
        assert_eq!(out.calls[0].name, "robot_walk");
        assert_eq!(out.calls[0].num("vx"), Some(0.5));
        assert_eq!(out.calls[0].num("seconds"), Some(2.0));
    }

    #[test]
    fn 一轮里两个工具_靠_index_分开() {
        let lines = vec![
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":0,"id":"a","function":{"name":"robot_stop","arguments":"{}"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":1,"id":"b","function":{"name":"robot_gesture","arguments":"{\"name\":"}}]}}]}"#,
            r#"data: {"choices":[{"delta":{"tool_calls":[{"index":1,"function":{"arguments":"\"wave\"}"}}]}}]}"#,
            "data: [DONE]",
        ];
        let mut c = client(&lines);
        let out = c.chat(&[Msg::user("站好挥手")], &[]).unwrap();
        assert_eq!(out.calls.len(), 2);
        assert_eq!(out.calls[0].name, "robot_stop");
        assert_eq!(out.calls[1].name, "robot_gesture");
        assert_eq!(out.calls[1].text("name"), Some("wave"));
    }

    #[test]
    fn 预签名_url_里的签名必须被抹掉() {
        // ⭐ 安全判据：那个 URL 本身就是凭据（谁拿到谁能下文件）
        let raw = r#"{"output":{"audio":{"url":"http://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/prod/qwen3-tts/x.wav?Expires=1796604994&OSSAccessKeyId=LTAI5tGzqbGcEmE58bXX&Signature=abc%2Fdef%3D","expires_at":1}}}"#;
        let safe = redact(raw);

        assert!(!safe.contains("Signature"), "⛔ 签名漏出去了：{safe}");
        assert!(!safe.contains("OSSAccessKeyId"), "⛔ AccessKeyId 漏出去了");
        assert!(!safe.contains("Expires="), "⛔ 过期参数也一起抹掉");
        // ⭐ 路径留着 —— 它能看出"哪个桶、哪个文件"，那不是秘密
        assert!(safe.contains("dashscope-result-bj.oss-cn-beijing.aliyuncs.com/prod/qwen3-tts/x.wav"));
        // 结构没被破坏（后面还有 JSON）
        assert!(safe.contains("\"expires_at\":1"));
    }

    #[test]
    fn 没有查询串的_url_原样留着() {
        let raw = r#"{"url":"https://example.com/a.png","note":"x"}"#;
        assert_eq!(redact(raw).trim(), raw);
    }

    #[test]
    fn 抹签名不动中文和普通文本() {
        let raw = "它说：往前走两步\n{\"a\":1}";
        assert_eq!(redact(raw).trim(), raw);
    }

    #[test]
    fn 出错时要把服务端说的话带上() {
        // ⭐ 这条是"日志准则"的判据：**报错只许说知道的事实** ——
        //    而我们知道的不止 "403"，服务端还说了为什么。
        let mut r = Replay::of(&[
            r#"{"error":{"message":"Access to model denied.","code":"AccessDenied.Unpurchased"}}"#,
        ]);
        r.fail = Some("curl 退出码 22：The requested URL returned error: 403".to_string());
        let mut c = LlmHttp::new(Config::dashscope("qwen-plus"), r, "sk-假的");

        let err = c.chat(&[Msg::user("你好")], &[]).unwrap_err();

        assert!(err.contains("403"), "要带上 curl 说的原因：{err}");
        assert!(
            err.contains("AccessDenied.Unpurchased"),
            "⛔ 服务端说的话被丢了（只报 403 等于没说）：{err}"
        );
    }

    #[test]
    fn 模型报错要变成_err_而不是空回答() {
        let lines = vec![r#"data: {"error":{"message":"Invalid API-key provided."}}"#];
        let mut c = client(&lines);
        let err = c.chat(&[Msg::user("你好")], &[]).unwrap_err();
        assert!(err.contains("Invalid API-key"), "实际：{err}");
    }

    #[test]
    fn 坏行不会整趟崩掉() {
        let lines = vec![
            "data: {这行坏了",
            r#"data: {"choices":[{"delta":{"content":"还在"}}]}"#,
            "data: [DONE]",
        ];
        let mut c = client(&lines);
        let out = c.chat(&[Msg::user("你好")], &[]).unwrap();
        assert_eq!(out.text, "还在");
    }

    // ── 发出去的东西长什么样 ──

    #[test]
    fn 请求体是_openai_兼容的形状() {
        let mut c = client(&["data: [DONE]"]);
        c.chat(&[Msg::user("往前走两步")], brain_core::tools::TOOLS).unwrap();

        let body: Json = json::parse(&c.transport.seen_body.borrow()).unwrap();
        assert_eq!(body.get("model").and_then(Json::as_str), Some("qwen-plus"));
        assert_eq!(body.get("stream").and_then(Json::as_bool), Some(true));
        assert!(body.get("tools").and_then(Json::as_arr).is_some_and(|t| t.len() >= 5));
        assert_eq!(
            body.get("messages").and_then(Json::as_arr).and_then(|m| m.first()).and_then(|m| m.get("role")).and_then(Json::as_str),
            Some("user")
        );
    }

    #[test]
    fn 工具结果要指回它那次调用() {
        let msgs = vec![
            Msg::user("往前走两步"),
            Msg::assistant_calling("", vec![ToolCall { id: "call_abc".into(), name: "robot_walk".into(), args: vec![] }]),
            Msg::tool_result("call_abc", "已下发"),
        ];
        let mut c = client(&["data: [DONE]"]);
        c.chat(&msgs, &[]).unwrap();

        let body: Json = json::parse(&c.transport.seen_body.borrow()).unwrap();
        let sent = body.get("messages").and_then(Json::as_arr).unwrap();

        // assistant 那条**必须**带着 tool_calls（否则协议上对不上号）
        let asst = sent[1].get("tool_calls").and_then(Json::as_arr);
        assert_eq!(asst.map(<[Json]>::len), Some(1), "assistant 丢了 tool_calls");

        // tool 那条必须指回那个 id
        assert_eq!(sent[2].get("tool_call_id").and_then(Json::as_str), Some("call_abc"));
        assert_eq!(sent[2].get("role").and_then(Json::as_str), Some("tool"));
    }

    #[test]
    fn 密钥不许出现在请求体里() {
        let mut c = client(&["data: [DONE]"]);
        c.chat(&[Msg::user("你好")], &[]).unwrap();
        let body = c.transport.seen_body.borrow().clone();
        assert!(!body.contains("sk-"), "⛔ 密钥漏进请求体了：{body}");
    }

    #[test]
    fn debug_不许把密钥打出来() {
        let c = client(&["data: [DONE]"]);
        let text = format!("{c:?}");
        assert!(!text.contains("sk-"), "⛔ Debug 把密钥打出来了：{text}");
        assert!(text.contains("已隐去"));
    }

    // ── ⭐ 工具参数的 schema：**全部来自 core 那张参数表**（一个字段都不自己编）──

    #[test]
    fn 工具的_schema_带着区间和白名单() {
        let mut c = client(&["data: [DONE]"]);
        c.chat(&[Msg::user("走")], brain_core::tools::TOOLS).unwrap();

        let body: Json = json::parse(&c.transport.seen_body.borrow()).unwrap();
        let tools: Vec<Json> = body.get("tools").and_then(Json::as_arr).unwrap().to_vec();
        let get = |name: &str| -> Json {
            tools
                .iter()
                .find(|t| {
                    t.get("function").and_then(|f| f.get("name")).and_then(Json::as_str) == Some(name)
                })
                .cloned()
                .unwrap_or_else(|| panic!("工具表里没有 {name}"))
        };
        let params = |name: &str| -> Json {
            get(name).get("function").and_then(|f| f.get("parameters")).cloned().unwrap()
        };

        // ── robot_walk：数字带区间、必填、不收多余参数 ──
        let ps = params("robot_walk");
        let vx = ps.get("properties").and_then(|p| p.get("vx")).cloned().unwrap();
        assert_eq!(vx.get("type").and_then(Json::as_str), Some("number"));
        assert_eq!(vx.get("minimum").and_then(Json::as_f64), Some(-1.0));
        assert_eq!(vx.get("maximum").and_then(Json::as_f64), Some(1.0));

        let req = ps.get("required").and_then(Json::as_arr).unwrap();
        assert_eq!(req.len(), 1, "只有 seconds 是必填");
        assert_eq!(req[0].as_str(), Some("seconds"));

        assert_eq!(
            ps.get("additionalProperties").and_then(Json::as_bool),
            Some(false),
            "要和 check() 那条「不认识的参数要拒」对上"
        );

        // ── robot_set_mode：白名单出成 enum ──
        let mode = params("robot_set_mode").get("properties").and_then(|p| p.get("mode")).cloned().unwrap();
        assert_eq!(mode.get("type").and_then(Json::as_str), Some("string"));
        let list = mode.get("enum").and_then(Json::as_arr).unwrap();
        assert!(list.iter().any(|v| v.as_str() == Some("stand")), "enum 里没有 stand");
        assert_eq!(list.len(), brain_core::tools::MODES.len(), "enum 应该就是那张白名单");

        // ── 无参数的工具：properties 空对象、required 空数组 ──
        let ps = params("robot_estop");
        assert_eq!(ps.get("properties").and_then(Json::as_obj).map(<[(String, Json)]>::len), Some(0));
        assert_eq!(ps.get("required").and_then(Json::as_arr).map(<[Json]>::len), Some(0));
    }
}
