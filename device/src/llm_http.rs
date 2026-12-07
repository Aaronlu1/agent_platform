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

// ⚠️ 那几个 `std::io` / `std::process` 的 import **跟着传输层搬走了**
//    （它们原来在这儿，是因为 curl 那套原先是这个文件的一部分）。
use brain_core::port::{Llm, LlmOutcome, Msg, Role, ToolCall, ToolSpec, Value};

use crate::json::{self, Json};
use crate::transport::{env_or_none, Transport};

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
    use crate::transport::redact;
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
        // ⭐ 工具表**由场景给**（这里是「小小白」那份样例）—— ⛔ core 里没有默认的那张
        let tools = crate::fake::xiaoxiaobai().tools;
        c.chat(&[Msg::user("往前走两步")], &tools).unwrap();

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
        let tools = crate::fake::xiaoxiaobai().tools;
        c.chat(&[Msg::user("走")], &tools).unwrap();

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
        assert_eq!(list.len(), crate::fake::MODES.len(), "enum 应该就是那张白名单");

        // ── 无参数的工具：properties 空对象、required 空数组 ──
        let ps = params("robot_estop");
        assert_eq!(ps.get("properties").and_then(Json::as_obj).map(<[(String, Json)]>::len), Some(0));
        assert_eq!(ps.get("required").and_then(Json::as_arr).map(<[Json]>::len), Some(0));
    }
}
