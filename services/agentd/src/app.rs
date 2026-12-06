//! 应用层：**请求 → 响应**这套逻辑（⛔ 不碰 socket，所以能单测）。
//!
//! ⭐ 它只做三件事：**刷新提示词 → 让大脑走一轮 → 把结果摆出来**。
//!    ⛔ 逻辑一个字都不在这里（在 `core`）· ⛔ 也不在这里碰外部世界（在 `device`）。
//!
//! ## 三条规矩
//!
//! 1. **一次只处理一句** —— 大脑是有状态的（`Mutex` 锁着），并发问它会串味
//! 2. ⛔ **system / tool 那些消息不上页面** —— 它们要看得见，但去 `/prompt` 那一页看
//!    （混进对话里既乱、又把内部结构泄给看页面的人）
//! 3. ⛔ **用户输入拼进 HTML 前必须转义**（见 `http::html_escape`）

use std::sync::{Arc, Mutex};

use brain_core::port::{Body, Ear, Intent, Llm, Note, NoNotebook, Notebook, Role, ToolSpec, Voice};
use brain_core::prompt::{system_prompt, Persona};
use brain_core::{tools, Brain, TurnReport};
use brain_device::json::{self, Json};

use crate::http::{form_get, html_escape, url_encode, Request, Response};

/// 页面上最多显示多少条历史（`Brain` 自己留着全部，这里只是别把页面撑爆）。
const SHOW_LAST: usize = 40;

struct State<L: Llm, B: Body, N: Notebook> {
    brain: Brain<L, B, N>,
    /// 上一轮的意图 / 被拒 —— 摆出来给人看（"它到底动没动"）。
    last: Option<TurnReport>,
}

/// ⭐ 第三个类型参数是**笔记本**（长期记忆 + 知识库），默认 [`NoNotebook`] ——
/// 于是"不需要记事"的那些用法（判据、演示）不用管它。
///
/// ⚠️ **不给 `N: Default` 约束** —— 因为真正要用的那个（`FileNotebook`）没有 `Default`
/// （它有**路径**，⛔ 不该有个"默认路径"这种悄悄生效的东西）。
pub struct App<L: Llm, B: Body, N: Notebook = NoNotebook> {
    persona: Persona,
    tools: Vec<ToolSpec>,
    state: Mutex<State<L, B, N>>,
    /// ⭐ **嗓子**（文本 → 语音）。
    ///
    /// ⚠️ 用 `Arc<dyn Voice>` 而**不是**再加一个类型参数（`App<L,B,N,V>`）：
    ///    四个泛型参数会让每一处签名都变长，而这条路**不在热路径上**（点一下才合成一次）。
    ///    ⭐ 而且 `None` 是**合法状态**（假大脑模式下没嗓子）——
    ///    那时页面**不给**播放器，而不是给一个点了报错的按钮。
    voice: Option<Arc<dyn Voice + Send + Sync>>,
    /// ⭐ **耳朵**（语音 → 文本）。同 [`App::voice`]，也是可选的。
    ear: Option<Arc<dyn Ear + Send + Sync>>,
}

impl<L: Llm, B: Body> App<L, B, NoNotebook> {
    /// ⭐ **记不了事**的那个（演示 / 判据用）。
    ///
    /// ⚠️ 挂在具体类型上是为了**能推断**（同 `Brain::new` 那条注释：
    ///    Rust 的默认类型参数不参与推断）。
    ///    这时记事会**明确回"没配笔记本"**，⛔ 而不是假装记下了。
    pub fn without_notebook(persona: Persona, llm: L, body: B) -> Self {
        build_app(persona, llm, body, NoNotebook)
    }
}

impl<L: Llm, B: Body, N: Notebook> App<L, B, N> {
    /// ⭐ `notebook` 必须**显式给** —— ⛔ 不静默拿一个默认的。
    pub fn new(persona: Persona, llm: L, body: B, notebook: N) -> Self {
        build_app(persona, llm, body, notebook)
    }

    /// ⭐ 配一把嗓子（文本 → 语音）。不给就是**没嗓子** ——
    /// 那时页面**不显示**播放器（⛔ 不给一个点了报错的按钮）。
    pub fn with_voice(mut self, voice: Arc<dyn Voice + Send + Sync>) -> Self {
        self.voice = Some(voice);
        self
    }

    /// ⭐ 配一只耳朵（语音 → 文本）。不给就**不显示**录音按钮。
    pub fn with_ear(mut self, ear: Arc<dyn Ear + Send + Sync>) -> Self {
        self.ear = Some(ear);
        self
    }

    /// ⭐ 拿记忆（组装提示词要用）。
    ///
    /// ⚠️ 读不到**不该让整轮失败**，但 ⛔ **也不许悄悄当"没有记忆"** —— 所以说出来。
    fn memories_or_warn(&self, brain: &Brain<L, B, N>) -> Vec<Note> {
        match brain.notebook().memories() {
            Ok(m) => m,
            Err(why) => {
                eprintln!("⚠️ 读不了记忆：{why}（这一轮先不带记忆）");
                Vec::new()
            }
        }
    }

    /// ⭐ 说一句，走完一整轮。
    ///
    /// ⚠️ **每轮都先刷新 system 提示词** —— 机器人状态（模式/电量）会变，
    ///    提示词里那句话**必须跟着变**，否则模型看到的是开机那一刻的样子。
    pub fn say(&self, text: &str) -> Result<TurnReport, String> {
        let mut st = self.state.lock().map_err(|_| "内部锁坏了".to_string())?;
        // ⭐ 每轮都取一次记忆 —— 上一轮刚记下的那条，这一轮就该带上
        let memories = self.memories_or_warn(&st.brain);
        let prompt = system_prompt(&self.persona, &st.brain.body_state(), &self.tools, &memories);
        st.brain.refresh_system(prompt);
        let report = st.brain.turn(text)?;
        st.last = Some(report.clone());
        Ok(report)
    }

    /// 现在的 system 提示词（给人看的那一页）。
    pub fn prompt_text(&self) -> String {
        let Ok(st) = self.state.lock() else { return "（内部锁坏了）".to_string() };
        let memories = self.memories_or_warn(&st.brain);
        let prompt = system_prompt(&self.persona, &st.brain.body_state(), &self.tools, &memories);
        format!(
            "{prompt}\n\n——\n模型看到的工具表（{} 个）：\n{}\n\n——\n记忆（{} 条，都在上面那段里）：\n{}",
            self.tools.len(),
            self.tools.iter().map(|t| format!("  {} —— {}", t.name, t.desc)).collect::<Vec<_>>().join("\n"),
            memories.len(),
            if memories.is_empty() {
                "  （还没有 —— 跟它说点什么，让它用 memory_save 记下来）".to_string()
            } else {
                memories.iter().map(|m| format!("  - {}", m.text)).collect::<Vec<_>>().join("\n")
            }
        )
    }

    // ─────────────────────── 路由 ───────────────────────

    pub fn handle(&self, req: &Request) -> Response {
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", "/") => self.page(None),
            ("GET", "/prompt") => Response::text(200, self.prompt_text()),
            ("GET", "/say") => self.say_audio(req),
            ("GET", "/health") => Response::text(200, "ok\n"),
            ("POST", "/chat") => self.chat_form(req),
            ("POST", "/api/chat") => self.chat_json(req),
            ("POST", "/learn") => self.learn_form(req),
            ("POST", "/listen") => self.listen(req),
            ("GET", _) => Response::not_found(),
            ("POST", _) => Response::not_found(),
            _ => Response::text(405, "只支持 GET 和 POST\n"),
        }
    }

    /// ⭐ **把一句话念出来** → 返回 wav 字节。
    ///
    /// ⚠️ 是 GET（`<audio src=…>` 只能 GET），所以那句话走**查询串**。
    ///    页面用 [`url_encode`] 编过，这里用 `form_get` 解 —— 两边是同一套。
    fn say_audio(&self, req: &Request) -> Response {
        let Some(voice) = &self.voice else {
            // ⚠️ 没配嗓子就**明说**，⛔ 不给个空音频让浏览器干等
            return Response::text(503, "这台没配嗓子（加 --live 才有）\n");
        };
        let text = match form_get(&req.query, "t") {
            Some(t) if !t.trim().is_empty() => t,
            _ => return Response::text(400, "缺少 t（要念的那句话）\n"),
        };
        match voice.say(&text) {
            Ok(bytes) => Response::binary(200, "audio/wav", bytes),
            // ⚠️ 出错要**把它说的话带上**（可能带服务端原话）
            Err(why) => Response::text(502, format!("念不出来：{why}\n")),
        }
    }

    fn chat_form(&self, req: &Request) -> Response {
        let Some(text) = form_get(&req.body, "message") else {
            return Response::text(400, "缺少 message 字段\n");
        };
        // 空提交当"刷新页面"，⛔ 不拿一个空消息去打模型（白花钱）
        if text.trim().is_empty() {
            return self.page(None);
        }
        match self.say(&text) {
            Ok(_) => self.page(None),
            Err(why) => self.page(Some((true, why))),
        }
    }

    /// ⭐⭐ **听**：浏览器发来一段**裸 PCM** → 套成 wav → ASR → **然后照常走一轮对话**。
    ///
    /// ⚠️ 为什么收**裸 PCM**：见 [`MIC_HTML`] 那段（那样**不用转码**）。
    /// ⚠️ 为什么走**表单（base64）而不是二进制体**：`Request.body` 是**文本** ——
    ///    这个服务只收表单和 JSON。base64 和我们**发给 ASR 的表示是同一种**，
    ///    所以两头一致、不用为它开一条二进制通道。
    ///    ⭐ 真要收文件上传时再改（那时才值得动）。
    fn listen(&self, req: &Request) -> Response {
        let Some(ear) = &self.ear else {
            return Response::json(503, json_err("这台没配耳朵（加 --live 才有）"));
        };

        let Some(rate) = form_get(&req.body, "rate").and_then(|r| r.trim().parse::<u32>().ok()) else {
            return Response::json(400, json_err("rate 不对（要一个整数采样率）"));
        };
        if !(4000..=192_000).contains(&rate) {
            return Response::json(400, json_err("rate 超出 4000..192000"));
        }

        let Some(b64) = form_get(&req.body, "pcm") else {
            return Response::json(400, json_err("缺少 pcm"));
        };
        let pcm = match brain_device::b64::decode(&b64) {
            Ok(v) => v,
            Err(why) => return Response::json(400, json_err(&format!("pcm 不是合法 base64：{why}"))),
        };
        // ⚠️ 16 位采样 ⇒ 字节数必须是**偶数**。奇数说明传坏了，
        //    ⛔ 别硬凑（凑出来的症状是"识别成一堆噪声"，看着像模型的问题）
        if pcm.is_empty() || pcm.len() % 2 != 0 {
            return Response::json(400, json_err("pcm 长度不对（要是偶数个字节）"));
        }
        let samples: Vec<i16> = pcm.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect();
        // ⭐ **就在这里套头** —— 浏览器发裸的，我们知道格式
        let wav = brain_device::wav::from_pcm16(&samples, rate, 1);

        let heard = match ear.hear(&wav) {
            Ok(h) => h,
            // ⚠️ 听不清就**说清是哪一步**（是我们套的头不对，还是模型那边的问题）
            Err(why) => return Response::json(502, json_err(&format!("没听清：{why}"))),
        };

        match self.say(&heard.text) {
            Ok(report) => Response::json(
                200,
                json::write(&Json::Obj(vec![
                    ("heard".to_string(), Json::str(heard.text)),
                    // ⭐ 模型白送的语种和情绪，也回给页面（用不用随它）
                    ("language".to_string(), opt_str(heard.language)),
                    ("emotion".to_string(), opt_str(heard.emotion)),
                    ("reply".to_string(), Json::str(report.reply)),
                    (
                        "intents".to_string(),
                        Json::Arr(report.intents.iter().map(|i| Json::str(intent_text(i))).collect()),
                    ),
                    (
                        "refused".to_string(),
                        Json::Arr(report.refused.iter().map(|r| Json::str(r.clone())).collect()),
                    ),
                ])),
            ),
            Err(why) => Response::json(502, json_err(&why)),
        }
    }

    /// ⭐ **教它一份资料**（进知识库，按需检索）。
    ///
    /// ⚠️ 和对话里那句"记住…"是**两条路**：
    /// - 对话 → 模型自己判断 → `memory_save`（短、**常驻**提示词）
    /// - 这里 → 人**明确**喂一篇 → 知识库（长、**按需**检索）
    fn learn_form(&self, req: &Request) -> Response {
        let title = form_get(&req.body, "title").unwrap_or_default();
        let text = form_get(&req.body, "text").unwrap_or_default();
        if text.trim().is_empty() {
            return self.page(Some((true, "资料内容是空的 —— 没喂进去".to_string())));
        }

        let Ok(mut st) = self.state.lock() else {
            return Response::text(500, "内部锁坏了\n");
        };
        let title = if title.trim().is_empty() { "（没标题）".to_string() } else { title.trim().to_string() };
        match st.brain.notebook_mut().learn(&title, &text) {
            Ok(()) => {
                let (m, d) = st.brain.notebook().stats();
                drop(st);
                self.page(Some((false, format!("喂进去了：《{title}》—— 现在知识库 {d} 篇、记忆 {m} 条"))))
            }
            // ⚠️ 教不进去就说清为什么（太长？没配笔记本？）
            Err(why) => {
                drop(st);
                self.page(Some((true, format!("没喂进去：{why}"))))
            }
        }
    }

    fn chat_json(&self, req: &Request) -> Response {
        let parsed = json::parse(&req.body).map_err(|e| format!("请求体不是合法 JSON：{e}"));
        let message = parsed
            .as_ref()
            .ok()
            .and_then(|v| v.get("message"))
            .and_then(Json::as_str)
            .unwrap_or("")
            .to_string();
        if message.trim().is_empty() {
            return Response::json(400, r#"{"error":"缺少 message"}"#.to_string());
        }

        match self.say(&message) {
            Ok(report) => Response::json(
                200,
                json::write(&Json::Obj(vec![
                    ("reply".to_string(), Json::str(report.reply)),
                    (
                        "intents".to_string(),
                        Json::Arr(report.intents.iter().map(|i| Json::str(intent_text(i))).collect()),
                    ),
                    (
                        "refused".to_string(),
                        Json::Arr(report.refused.iter().map(|r| Json::str(r.clone())).collect()),
                    ),
                    ("rounds".to_string(), Json::Num(report.rounds as f64)),
                ])),
            ),
            // ⚠️ 出错时**把它说的话带上** —— ⛔ 不给一个光秃秃的 500
            Err(why) => Response::json(502, json::write(&Json::Obj(vec![("error".to_string(), Json::str(why))]))),
        }
    }

    // ─────────────────────── 页面 ───────────────────────

    /// `flash` = `(是不是坏消息, 话)` —— 干完一件事回来说一句。
    fn page(&self, flash: Option<(bool, String)>) -> Response {
        let Ok(st) = self.state.lock() else {
            return Response::text(500, "内部锁坏了\n");
        };

        let mut log = String::new();
        let msgs = st.brain.messages();
        let start = msgs.len().saturating_sub(SHOW_LAST);
        for m in &msgs[start..] {
            let (who, class) = match m.role {
                Role::User => ("你", "me"),
                Role::Assistant if !m.text.trim().is_empty() => ("小小白", "bot"),
                // ⛔ system / tool / 空的 assistant 都不上页面（要看去 /prompt）
                _ => continue,
            };
            // ⭐ 能念出来的，气泡里放个播放器。
            //    ⛔ **没有一行 JS** —— `<audio controls>` 就是浏览器原生的按钮。
            //    ⭐ 而 `preload="none"` 意味着**点了才去合成** —— 合成要花钱，
            //      不该一打开页面就把每句都念一遍。
            let audio = if self.voice.is_some() && matches!(m.role, Role::Assistant) {
                // ⚠️ 那句文本要**编过**才能进 URL（不编的话 `&` `#` 会把 URL 截断）
                format!(
                    "<audio controls preload=\"none\" src=\"/say?t={}\"></audio>",
                    url_encode(m.text.trim())
                )
            } else {
                String::new()
            };
            log.push_str(&format!(
                "<div class=\"m {class}\"><span class=\"who\">{who}</span>{}{audio}</div>",
                html_escape(&m.text)
            ));
        }
        if log.is_empty() {
            log.push_str("<div class=\"empty\">还没说过话。说一句试试。</div>");
        }

        // 上一轮它到底做了什么 —— "嘴上说了" 和 "真的下发了" 是两回事
        let mut did = String::new();
        if let Some(r) = &st.last {
            for i in &r.intents {
                did.push_str(&format!("<div class=\"did\">⭐ 下发给小脑：{}</div>", html_escape(&intent_text(i))));
            }
            for x in &r.refused {
                did.push_str(&format!("<div class=\"no\">⛔ 被拒：{}</div>", html_escape(x)));
            }
        }

        let flash_html = match flash {
            Some((true, msg)) => format!("<div class=\"err\">⛔ {}</div>", html_escape(&msg)),
            Some((false, msg)) => format!("<div class=\"ok\">✅ {}</div>", html_escape(&msg)),
            None => String::new(),
        };

        // ⭐ 笔记本的条数 + 喂资料的口子（⚠️ 它是"教资料"，不是"说一句话"）
        let (m, d) = st.brain.notebook().stats();
        let learn = format!(
            "<details class=\"learn\"><summary>📚 教它一份资料（现在知识库 {d} 篇 · 记忆 {m} 条）</summary>\
             <form method=\"post\" action=\"/learn\">\
             <input name=\"title\" placeholder=\"标题（不填也行）\">\
             <textarea name=\"text\" rows=\"5\" placeholder=\"把资料贴这儿 —— 它以后能用 recall 查到\"></textarea>\
             <button>喂进去</button>\
             </form>\
             <p class=\"hint\">⚠️ 短的一句事实（\"用户叫小明\"）不用放这儿 —— 直接跟它说，它会自己记。\
             这里放的是<b>长资料</b>。</p></details>"
        );

        // ⛔ 没配耳朵时**不给录音按钮** —— 不给一个点了报错的按钮（同播放器那条）
        let mic = if self.ear.is_some() { MIC_HTML } else { "" };

        Response::html(
            200,
            format!("{PAGE_HEAD}{log}{PAGE_AFTER_LOG}{flash_html}{did}{learn}{PAGE_FORM}{mic}{PAGE_END}"),
        )
    }
}

/// 一个只有 error 的 JSON 响应体。
fn json_err(msg: &str) -> String {
    json::write(&Json::Obj(vec![("error".to_string(), Json::str(msg.to_string()))]))
}

/// `Option<String>` → JSON（`None` 就是 `null`）。
///
/// ⚠️ 用 `null` 而不是空串 —— 空串是"识别出来是空的"，`null` 是"模型没给这一样"。
///    这两件事不一样，⛔ 别混。
fn opt_str(v: Option<String>) -> Json {
    match v {
        Some(s) => Json::str(s),
        None => Json::Null,
    }
}

/// 组装（两个入口共用这几行）。
fn build_app<L: Llm, B: Body, N: Notebook>(persona: Persona, llm: L, body: B, notebook: N) -> App<L, B, N> {
    let tools = tools::enabled(persona.can_move);
    let prompt = system_prompt(&persona, &body.state(), &tools, &[]);
    let brain = Brain::new(llm, body, prompt).with_tools(tools.clone()).with_notebook(notebook);
    App { persona, tools, state: Mutex::new(State { brain, last: None }), voice: None, ear: None }
}

/// 把意图说成人话 —— ⛔ 意图是给机器的，页面上要说人话。
pub fn intent_text(i: &Intent) -> String {
    match i {
        Intent::SetMode { name } => format!("切模式 → {name}"),
        Intent::Walk { vx, vy, wtheta, seconds } => {
            format!("走 {seconds} 秒（vx={vx} vy={vy} wtheta={wtheta}）")
        }
        Intent::Gesture { name } => format!("做个动作 → {name}"),
        Intent::Stop => "停下".to_string(),
        Intent::Estop => "⛔ 急停".to_string(),
    }
}

// ⚠️ 页面里**没有 JS** —— 就是老老实实一个表单 POST。
//    （同上游那个判断：能用 `<meta refresh>` / 表单解决的，不为了好看引 JS。）
const PAGE_HEAD: &str = r#"<!doctype html>
<html lang="zh"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>小小白 · 大脑</title>
<style>
:root{color-scheme:dark}
body{margin:0;padding:1rem;background:#0f1115;color:#e6e6e6;
     font:15px/1.6 system-ui,-apple-system,"Segoe UI","Noto Sans SC",sans-serif}
h1{font-size:1.05rem;margin:0 0 .25rem;font-weight:600}
.meta{color:#8b93a1;font-size:.8rem;margin:0 0 1rem}
.meta a{color:#6ea8fe}
.log{display:flex;flex-direction:column;gap:.5rem;margin-bottom:1rem}
.m{padding:.5rem .75rem;border-radius:.6rem;max-width:46rem;white-space:pre-wrap;word-break:break-word}
.me{background:#1d2430;align-self:flex-end}
.bot{background:#161a22;border:1px solid #232936}
.who{display:block;font-size:.72rem;color:#7d879a;margin-bottom:.15rem}
.empty,.did,.no,.err{color:#8b93a1;font-size:.82rem}
.ok{color:#8fd48f;font-size:.85rem;margin:.4rem 0}
audio{display:block;margin-top:.4rem;height:2rem;max-width:100%}
.microw{display:flex;align-items:center;gap:.6rem;margin-top:.5rem}
#mic{background:#2b3341}
#mic:disabled{opacity:.5;cursor:default}
.learn{margin:1rem 0;max-width:46rem}
.learn summary{cursor:pointer;color:#8b93a1;font-size:.85rem}
.learn form{display:flex;flex-direction:column;gap:.4rem;margin-top:.5rem}
.learn textarea{padding:.6rem .75rem;border-radius:.5rem;border:1px solid #2b3341;
                background:#151a22;color:inherit;font:inherit;resize:vertical}
.learn button{align-self:flex-start}
.hint{color:#6f7787;font-size:.78rem;margin:.35rem 0 0}
.did{color:#8fd48f}.no{color:#e0a35c}.err{color:#f08a8a;white-space:pre-wrap}
form{display:flex;gap:.5rem;max-width:46rem}
input{flex:1;padding:.6rem .75rem;border-radius:.5rem;border:1px solid #2b3341;
      background:#151a22;color:inherit;font:inherit}
button{padding:.6rem 1rem;border-radius:.5rem;border:0;background:#3b6ef0;color:#fff;font:inherit;cursor:pointer}
</style></head><body>
<h1>小小白</h1>
<p class="meta">说一句，它会想、然后（能的话）动。 · <a href="/prompt">看它看到的提示词</a></p>
<div class="log">"#;

const PAGE_AFTER_LOG: &str = "</div>\n";

const PAGE_FORM: &str = r#"<form method="post" action="/chat" autocomplete="off">
  <input name="message" autofocus placeholder="说点什么…">
  <button>发送</button>
</form>
"#;

const PAGE_END: &str = "</body></html>\n";

/// ⭐ **录音那一小块**。
///
/// ## ⚠️ 这是本工程**唯一**一处 JS —— 而且不是偷懒
///
/// 浏览器录音**没有 HTML-only 的做法**：`getUserMedia` 和 `AudioContext`
/// 只能在 JS 里调。⛔ 不是"为了好看"引的 JS（那正是我们一直拒绝的）。
///
/// ## ⭐ 它为什么发**裸 PCM**（⛔ 不是 `MediaRecorder` 的 webm）
///
/// | | 拿到什么 | 要不要转码 |
/// |---|---|---|
/// | `MediaRecorder` | webm/opus | ⚠️ 要 —— 而这台机器上**连 ffmpeg 都没有** |
/// | **`AudioContext`** | ⭐ **裸 PCM** | ⭐ **不要** —— 服务端套 44 字节的头就是 wav |
///
/// ⇒ 所以这里走第二条。🧪 那条路**闭环验过**（见 `device::wav` 和 `cmemory/03`）。
///
/// ## ⚠️ 两个"我知道它不完美"的地方
///
/// - `createScriptProcessor` **已废弃**，但所有现役浏览器都还支持，
///   而且**不需要再加载一个 worklet 模块文件**。自家用够了。
/// - 录音**上限 30 秒** —— 再长请求体就太大了（而且说话也不用那么长）。
const MIC_HTML: &str = r#"<div class="microw">
<button type="button" id="mic">🎤 说一句</button>
<span id="micnote" class="hint"></span>
</div>
<script>
(function () {
  const btn = document.getElementById('mic'), note = document.getElementById('micnote');
  const MAX_S = 30;
  if (!navigator.mediaDevices || !window.AudioContext) {
    btn.disabled = true; note.textContent = '这个浏览器不支持录音'; return;
  }
  let rec = null;
  btn.onclick = async () => {
    if (rec) { stop(); return; }
    try {
      const stream = await navigator.mediaDevices.getUserMedia({audio: true});
      const ctx = new AudioContext();
      const proc = ctx.createScriptProcessor(4096, 1, 1);
      const chunks = [];
      proc.onaudioprocess = e => chunks.push(new Float32Array(e.inputBuffer.getChannelData(0)));
      const src = ctx.createMediaStreamSource(stream);
      src.connect(proc); proc.connect(ctx.destination);
      rec = {stream, ctx, proc, src, chunks, rate: ctx.sampleRate, t: Date.now()};
      btn.textContent = '⏹ 正在听…（点一下停）';
      note.textContent = '';
      rec.timer = setInterval(() => {
        const s = (Date.now() - rec.t) / 1000;
        if (s >= MAX_S) { stop(); } else { note.textContent = s.toFixed(0) + ' 秒'; }
      }, 200);
    } catch (e) { note.textContent = '⛔ 开不了麦克风：' + e.message; }
  };
  function stop() {
    const r = rec; rec = null;
    clearInterval(r.timer);
    btn.textContent = '🎤 说一句';
    r.proc.disconnect(); r.src.disconnect();
    r.stream.getTracks().forEach(t => t.stop());
    r.ctx.close();
    let n = 0; r.chunks.forEach(c => n += c.length);
    if (n < r.rate * 0.3) { note.textContent = '太短了，再多说一点'; return; }
    const pcm = new Int16Array(n);
    let i = 0;
    for (const c of r.chunks) for (const x of c) {
      const s = Math.max(-1, Math.min(1, x));
      pcm[i++] = s < 0 ? s * 0x8000 : s * 0x7fff;
    }
    const bytes = new Uint8Array(pcm.buffer);
    let bin = '';
    for (let j = 0; j < bytes.length; j += 0x8000) {
      bin += String.fromCharCode.apply(null, bytes.subarray(j, j + 0x8000));
    }
    note.textContent = '在想…';
    fetch('/listen', {
      method: 'POST',
      headers: {'Content-Type': 'application/x-www-form-urlencoded'},
      body: 'rate=' + r.rate + '&pcm=' + encodeURIComponent(btoa(bin))
    }).then(res => res.json()).then(j => {
      if (j.error) { note.textContent = '⛔ ' + j.error; return; }
      location.href = '/';
    }).catch(e => { note.textContent = '⛔ ' + e; });
  }
})();
</script>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::parse_request;
    use brain_core::port::Value;
    use brain_device::{FakeBody, FakeLlm};

    fn app() -> App<FakeLlm, FakeBody> {
        App::without_notebook(Persona::default(), FakeLlm::say("你好呀，我是小小白。"), FakeBody::new())
    }

    fn get(path: &str) -> Request {
        parse_request(&format!("GET {path} HTTP/1.1\r\n\r\n")).unwrap()
    }

    fn post_form(path: &str, body: &str) -> Request {
        parse_request(&format!("POST {path} HTTP/1.1\r\n\r\n{body}")).unwrap()
    }

    #[test]
    fn 首页能打开() {
        let res = app().handle(&get("/"));
        assert_eq!(res.status, 200);
        assert!(res.body_str().contains("小小白"));
    }

    #[test]
    fn 没见过的路径是_404() {
        assert_eq!(app().handle(&get("/nope")).status, 404);
    }

    #[test]
    fn 奇怪的动词是_405() {
        let req = parse_request("DELETE / HTTP/1.1\r\n\r\n").unwrap();
        assert_eq!(app().handle(&req).status, 405);
    }

    #[test]
    fn 说一句会出现在页面上() {
        let a = app();
        let res = a.handle(&post_form("/chat", "message=%E4%BD%A0%E5%A5%BD")); // "你好"
        assert_eq!(res.status, 200);
        assert!(res.body_str().contains("你好"), "用户那句没上页面");
        assert!(res.body_str().contains("你好呀，我是小小白。"), "回复没上页面");
    }

    #[test]
    fn 空提交不打模型() {
        let a = app();
        // 用空格提交 —— 页面刷新了，但**不该去花钱打一次模型**
        let res = a.handle(&post_form("/chat", "message=+"));
        assert_eq!(res.status, 200);
        assert!(!res.body_str().contains("小小白<span"), "空提交不该产生一轮对话：{}", res.body_str());
    }

    #[test]
    fn 提示词不上页面_但去_prompt_能看() {
        let a = app();
        let res = a.handle(&post_form("/chat", "message=hi"));
        assert!(!res.body_str().contains("[身体控制]"), "⛔ system 提示词混进对话页了");

        let p = a.handle(&get("/prompt"));
        assert!(p.body_str().contains("[身体控制]"), "提示词那一页应该看得到");
        assert!(p.body_str().contains("robot_walk"), "应该列出工具表");
    }

    #[test]
    fn 用户输入被转义_不会变成页面上的脚本() {
        let a = app();
        let evil = "%3Cscript%3Ealert(1)%3C%2Fscript%3E"; // <script>alert(1)</script>
        let res = a.handle(&post_form("/chat", &format!("message={evil}")));
        assert!(!res.body_str().contains("<script>alert"), "⛔ 注入进去了");
        assert!(res.body_str().contains("&lt;script&gt;"), "应该被转义");
    }

    #[test]
    fn 上一轮下发了什么要摆出来() {
        let a = App::without_notebook(
            Persona::default(),
            FakeLlm::calls("robot_walk", vec![("seconds", Value::Num(2.0))]),
            FakeBody::new(),
        );
        let res = a.handle(&post_form("/chat", "message=%E8%B5%B0"));
        assert!(res.body_str().contains("下发给小脑"), "意图没摆出来：{}", res.body_str());
    }

    #[test]
    fn 被拒的也要摆出来() {
        let a = App::without_notebook(
            Persona::default(),
            FakeLlm::calls("robot_fly", vec![]),
            FakeBody::new(),
        );
        let res = a.handle(&post_form("/chat", "message=%E9%A3%9E"));
        assert!(res.body_str().contains("被拒"), "被拒没摆出来：{}", res.body_str());
    }

    #[test]
    fn json_接口能进能出() {
        let a = App::without_notebook(
            Persona::default(),
            FakeLlm::calls("robot_walk", vec![("seconds", Value::Num(2.0))]),
            FakeBody::new(),
        );
        let req = parse_request("POST /api/chat HTTP/1.1\r\n\r\n{\"message\":\"往前走两步\"}").unwrap();
        let res = a.handle(&req);

        assert_eq!(res.status, 200);
        let v = json::parse(&res.body_str()).unwrap();
        assert_eq!(v.get("reply").and_then(Json::as_str), Some("好嘞，看我的。"));
        let intents = v.get("intents").and_then(Json::as_arr).unwrap();
        assert_eq!(intents.len(), 1);
        assert!(intents[0].as_str().unwrap().contains("走 2 秒"));
    }

    #[test]
    fn json_接口缺字段要说清() {
        let req = parse_request("POST /api/chat HTTP/1.1\r\n\r\n{}").unwrap();
        let res = app().handle(&req);
        assert_eq!(res.status, 400);
        assert!(res.body_str().contains("message"));
    }

    // ── ⭐ 嗓子那条路 ──

    /// 一把假嗓子（⛔ 不起 curl、不花钱）。
    struct FakeVoice;
    impl Voice for FakeVoice {
        fn say(&self, text: &str) -> Result<Vec<u8>, String> {
            let mut v = b"RIFF".to_vec();
            v.extend_from_slice(text.as_bytes());
            Ok(v)
        }
    }

    fn app_with_voice() -> App<FakeLlm, FakeBody, NoNotebook> {
        app().with_voice(std::sync::Arc::new(FakeVoice))
    }

    #[test]
    fn 念出来那条路_真的返回_wav() {
        let a = app_with_voice();
        a.handle(&post_form("/chat", "message=hi")); // 先聊一句，页面上才有人可念

        let res = a.handle(&get("/say?t=%E4%BD%A0%E5%A5%BD")); // "你好"

        assert_eq!(res.status, 200);
        assert_eq!(res.content_type, "audio/wav");
        // ⭐ 是**字节**回的，而且里面就是那句原话（假嗓子把它塞在头后面）
        assert!(res.body.starts_with(b"RIFF"), "不是 wav：{:?}", &res.body[..4.min(res.body.len())]);
        assert!(res.body.windows(6).any(|w| w == "你好".as_bytes()), "念的不是那句话");
    }

    #[test]
    fn 没配嗓子时_明说没配_而不是给个空音频() {
        let res = app().handle(&get("/say?t=x"));
        assert_eq!(res.status, 503);
        assert!(res.body_str().contains("没配嗓子"), "{}", res.body_str());
    }

    #[test]
    fn 没给_t_要说清() {
        let res = app_with_voice().handle(&get("/say"));
        assert_eq!(res.status, 400);
        assert!(res.body_str().contains("缺少 t"));
    }

    #[test]
    fn 有嗓子时页面才有播放器() {
        // ⭐ 有嗓子：气泡里出现 `<audio>`，而且 src 指向 `念出来` 那条路
        let with = app_with_voice();
        with.handle(&post_form("/chat", "message=hi"));
        let page = with.handle(&get("/")).body_str().to_string();
        assert!(page.contains("<audio"), "有嗓子却没给播放器：{page}");
        assert!(page.contains("/say?t="), "播放器没指向 /say");
        // ⚠️ `preload="none"` —— 合成**要花钱**，不该一打开页面就全念一遍
        assert!(page.contains("preload=\"none\""), "⛔ 会一打开页面就去合成");
    }

    #[test]
    fn 没嗓子时_页面不给播放器() {
        // ⛔ 不给一个**点了报错**的按钮 —— 那比没有更坏
        let without = app();
        without.handle(&post_form("/chat", "message=hi"));
        assert!(!without.handle(&get("/")).body_str().contains("<audio"));
    }

    // ── ⭐ 知识库的导入入口 ──

    fn app_with_notes(tag: &str) -> (App<FakeLlm, FakeBody, brain_device::FileNotebook>, std::path::PathBuf) {
        let path = std::env::temp_dir().join(format!("agp-learn-{}-{tag}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let nb = brain_device::FileNotebook::open(&path).unwrap();
        (App::new(Persona::default(), FakeLlm::say("好"), FakeBody::new(), nb), path)
    }

    #[test]
    fn 喂一份资料_进得去_而且页面上条数会涨() {
        let (a, path) = app_with_notes("ok");

        // "保养" / "每三个月上一点润滑油"
        let res = a.handle(&post_form("/learn", "title=%E4%BF%9D%E5%85%BB&text=%E6%AF%8F%E4%B8%89%E4%B8%AA%E6%9C%88%E4%B8%8A%E6%B2%B9"));

        assert_eq!(res.status, 200);
        assert!(res.body_str().contains("喂进去了"), "没说喂进去了：{}", res.body_str());

        let page = a.handle(&get("/")).body_str().to_string();
        assert!(page.contains("知识库 1 篇"), "条数没涨：{page}");
        assert!(page.contains("教它一份资料"), "页面上没有那个口子");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 喂空的要说清_不许假装收下了() {
        let (a, path) = app_with_notes("empty");

        let res = a.handle(&post_form("/learn", "title=x&text=++"));

        assert_eq!(res.status, 200);
        assert!(res.body_str().contains("资料内容是空的"), "{}", res.body_str());
        assert!(!res.body_str().contains("喂进去了"), "⛔ 空的竟然说喂进去了");
        assert!(a.handle(&get("/")).body_str().contains("知识库 0 篇"), "空的被收下了");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 没配笔记本时_喂进去要明确失败() {
        // ⛔ 不许假装收下了
        let res = app().handle(&post_form("/learn", "title=x&text=y"));
        assert!(res.body_str().contains("没喂进去"), "{}", res.body_str());
        assert!(res.body_str().contains("没配笔记本"), "理由要说清：{}", res.body_str());
    }

    #[test]
    fn 每轮都刷新提示词() {
        // ⭐ 状态变了，提示词要跟着变 —— 不然模型看到的是开机那一刻的样子
        let a = app();
        a.handle(&post_form("/chat", "message=hi"));
        // 假躯体的状态是固定的，所以这里只验"刷新这条路是通的、没把对话弄丢"
        assert!(a.prompt_text().contains("stand"));
        assert!(a.prompt_text().contains("7.40"));
    }
}
