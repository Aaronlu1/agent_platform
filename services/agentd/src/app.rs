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

use brain_core::port::{Body, Ear, Heard, Intent, Llm, Note, NoNotebook, Notebook, Role, Value, Voice};
use brain_core::prompt::{briefing, Persona};
use brain_core::tools::Catalog;
use brain_core::{Brain, TurnReport};
use brain_device::json::{self, Json};

// ⚠️ 切那一刀之后，`html_escape` / `url_encode` **只归网页用** ⇒ 不在这边 import 了。
use crate::http::{form_get, Request, Response};

// ⚠️ 原来这儿有个 `SHOW_LAST`（"页面最多显示多少条历史"）——
//    切那一刀时发现：**它是网页的概念，⛔ 不是大脑的**。已经跟着 `web.rs` 走了。
//    ⭐ 判据是"关掉 `web` 之后它还编得过" —— 留着的话它会以 `dead_code` 的形式报出来。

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
    /// ⭐ **这个身体的目录**（它是什么样 + 它会什么）。
    ///
    /// ⚠️ 原来是 `tools: Vec<ToolSpec>` —— 但那丢了 `body_hint`（"这个身体是什么样"），
    ///    于是提示词和工具表得**两处各自算**。
    ///    ⇒ ⭐ 现在持有目录，[`briefing`] **一次给两样** ⇒ 对不上那个坑从构造上没了。
    catalog: Catalog,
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
    pub fn without_notebook(persona: Persona, llm: L, body: B, catalog: Catalog) -> Self {
        build_app(persona, llm, body, NoNotebook, catalog)
    }
}

impl<L: Llm, B: Body, N: Notebook> App<L, B, N> {
    /// ⭐ `notebook` 必须**显式给** —— ⛔ 不静默拿一个默认的。
    pub fn new(persona: Persona, llm: L, body: B, notebook: N, catalog: Catalog) -> Self {
        build_app(persona, llm, body, notebook, catalog)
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
        // ⭐ 每轮重拼（状态和记忆都会变）—— ⚠️ 工具表这一轮里**不变**，所以不用重发
        let persona = &self.persona;
        let b = briefing(persona, &st.brain.body_state(), &self.catalog, persona.can_move, &memories);
        st.brain.refresh_system(b.system);
        let report = st.brain.turn(text)?;
        st.last = Some(report.clone());
        Ok(report)
    }

    // ─────────────────────── ⭐ 界面要用的那几个只读口 ───────────────────────
    //
    // ⚠️ **这一组就是"移植件对外说的话"。**
    //    任何界面（网页 / 安卓 App / 板上的面板）都只需要这几个 ——
    //    ⛔ 一个都不该去碰 `brain` / `notebook` 的内部。
    //
    // ⭐ 加它们的直接原因：切 `web.rs` 那一刀时发现，
    //    原来 `page()` 是**伸手进 `State` 里掏**的（掏消息、掏上一轮报告、掏条数）
    //    ⇒ 那样 `App` 和"这一版网页"就**缠在一起**了，问不出"agentd 是不是移植件"。
    //
    // ⚠️⚠️ **为什么要 `#[allow(dead_code)]`**：
    //    关掉 `web` feature 之后，**本二进制里没人调它们**（界面就是唯一的调用方）。
    //    但它们**不是死代码** —— 它们是**给界面用的 API**，SuperDuck 的界面会调。
    //    ⛔ 所以不能拿 `#[cfg(feature = "web")]` 挡掉（那样"可移植的 API"就跟着界面一起没了，
    //       正好和这一刀的目的相反）。
    //    ⭐ 判据在 `app.rs` 自己的 tests 里 —— **测试直接调它们**（⛔ 不经任何界面）。

    /// 对话历史里**给人看的那几条**（⛔ `system` / `tool` / 空的 assistant 都不给）。
    #[allow(dead_code)]
    pub fn transcript(&self) -> Vec<(Role, String)> {
        let Ok(st) = self.state.lock() else { return Vec::new() };
        st.brain
            .messages()
            .iter()
            .filter(|m| match m.role {
                Role::User => true,
                Role::Assistant => !m.text.trim().is_empty(),
                _ => false,
            })
            .map(|m| (m.role, m.text.clone()))
            .collect()
    }

    /// 上一轮干了什么（意图 / 被拒）—— "到底动没动"。
    #[allow(dead_code)]
    pub fn last_report(&self) -> Option<TurnReport> {
        self.state.lock().ok().and_then(|st| st.last.clone())
    }

    /// ⭐ 它叫什么（**场景/产品**给的，⛔ 平台不预置）—— 终端/页面上挂个名字时用它。
    ///
    /// ⚠️ 原来终端那句**写死了「小小白：」** —— 🧪 换成 microduck 的场景之后，
    ///    它明明在说"我是小鸭子"，屏幕上却挂着"小小白："（同一类毛病）。
    pub fn name(&self) -> &str {
        self.persona.name.trim()
    }

    /// `(记忆条数, 知识库篇数)`。
    // ⚠️ 这个 `allow` 是**给"拿掉 web 那一半"用的** —— 那时只有网页用它（见 check-features.sh）
    #[allow(dead_code)]
    pub fn stats(&self) -> (usize, usize) {
        self.state.lock().map(|st| st.brain.notebook().stats()).unwrap_or((0, 0))
    }

    /// 有没有配嗓子 —— ⭐ 界面据此决定**给不给**播放器
    /// （⛔ 不给一个点了报错的按钮）。
    #[allow(dead_code)]
    pub fn has_voice(&self) -> bool {
        self.voice.is_some()
    }

    /// 有没有配耳朵 —— 同上，决定给不给 🎤。
    #[allow(dead_code)]
    pub fn has_ear(&self) -> bool {
        self.ear.is_some()
    }

    /// ⭐ **喂一份资料**（⛔ 不涉及怎么呈现）→ `(记忆条数, 知识库篇数)`。
    #[allow(dead_code)]
    pub fn learn(&self, title: &str, text: &str) -> Result<(usize, usize), String> {
        if text.trim().is_empty() {
            return Err("资料内容是空的".to_string());
        }
        let mut st = self.state.lock().map_err(|_| "内部锁坏了".to_string())?;
        let title = if title.trim().is_empty() { "（没标题）" } else { title.trim() };
        st.brain.notebook_mut().learn(title, text)?;
        Ok(st.brain.notebook().stats())
    }

    /// ⭐ **听一段 PCM**（⛔ 不涉及怎么呈现）→ `(听到了什么, 这一轮报告)`。
    ///
    /// ⚠️ 收的是**裸 PCM**（不是 wav）—— 头是**这儿**套的。为什么见 [`crate::web::MIC_HTML`]。
    pub fn listen(&self, pcm: &[u8], rate: u32) -> Result<(Heard, TurnReport), String> {
        // ⭐ **先查参数，再看端点有没有配。**
        //
        // ⚠️ 顺序有讲究（🧪 写判据时才发现原来反了）：
        //    - 参数坏 = **请求**的问题（400）⇒ 该先说
        //    - 没配耳朵 = **部署**的问题（503）
        //    ⛔ 反过来的话，一个坏请求会拿到"没配耳朵" ——
        //       而那句话**把人往"去配耳朵"上带**，其实病根在请求本身。
        if !(4000..=192_000).contains(&rate) {
            return Err("rate 超出 4000..192000".to_string());
        }
        // ⚠️ 16 位采样 ⇒ 字节数必须是**偶数**。奇数说明传坏了，
        //    ⛔ 别硬凑（凑出来的症状是"识别成一堆噪声"，看着像模型的问题）
        if pcm.is_empty() || !pcm.len().is_multiple_of(2) {
            return Err("pcm 长度不对（要是偶数个字节）".to_string());
        }

        let ear = self.ear.as_ref().ok_or("这台没配耳朵（加 --live 才有）")?;
        let samples: Vec<i16> = pcm.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect();
        let wav = brain_device::wav::from_pcm16(&samples, rate, 1);

        let heard = ear.hear(&wav).map_err(|why| format!("没听清：{why}"))?;
        let report = self.say(&heard.text)?;
        Ok((heard, report))
    }

    /// ⭐ **只清对话**（笔记本不动）—— 评测逐条跑要它。
    ///
    /// ⚠️ 不这么做的话，第二条用例会看到第一条的上下文 ⇒ **评测被污染**，
    ///    而那个差别会被**算到模型头上**（其实是评测器造成的）。
    pub fn reset_conversation(&self) {
        let Ok(mut st) = self.state.lock() else { return };
        let memories = st.brain.notebook().memories().unwrap_or_default();
        // ⭐ 和 `say()` 走**同一个** `briefing` —— ⛔ 不另写一份"重置用"的提示词
        //    （两份就会漂：重置之后的提示词和平时那一段长得不一样）
        let b = briefing(&self.persona, &st.brain.body_state(), &self.catalog, self.persona.can_move, &memories);
        st.brain.reset_conversation(b.system);
        st.last = None;
    }

    /// 现在的 system 提示词（给人看的那一页）。
    pub fn prompt_text(&self) -> String {
        let Ok(st) = self.state.lock() else { return "（内部锁坏了）".to_string() };
        let memories = self.memories_or_warn(&st.brain);
        let b = briefing(&self.persona, &st.brain.body_state(), &self.catalog, self.persona.can_move, &memories);
        let prompt = b.system;
        format!(
            "{prompt}\n\n——\n模型看到的工具表（{} 个）：\n{}\n\n——\n记忆（{} 条，都在上面那段里）：\n{}",
            b.tools.len(),
            b.tools.iter().map(|t| format!("  {} —— {}", t.name, t.desc)).collect::<Vec<_>>().join("\n"),
            memories.len(),
            if memories.is_empty() {
                "  （还没有 —— 跟它说点什么，让它用 memory_save 记下来）".to_string()
            } else {
                memories.iter().map(|m| format!("  - {}", m.text)).collect::<Vec<_>>().join("\n")
            }
        )
    }

    // ─────────────────────── 路由 ───────────────────────

    /// ⭐ **路由表** —— 一个是【JSON 面】（这里），一个是【网页】（[`crate::web`]）。
    ///
    /// ## ⚠️ 顺序要紧：**网页先问**
    ///
    /// 网页那几条（`/` · `/chat` · `/learn`）如果落在下面这张表里，
    /// 它们**出不了 HTML**（这张表只会出 JSON/文本）。
    /// ⇒ 所以先让 [`crate::web::handles`] 认领，认领了就直接交给它。
    ///
    /// ⭐ 而 `#[cfg(feature = "web")]` 那句话**就是可移植性的判据**：
    ///    把它关掉 ⇒ 网页那几条**根本不存在** ⇒ 剩下的**就是一个没有界面的 HTTP 大脑**。
    ///    🧪 `make check` 里有一段专门编这个组合（见 Makefile）。
    pub fn handle(&self, req: &Request) -> Response {
        #[cfg(feature = "web")]
        if crate::web::handles(req) {
            return crate::web::handle(self, req);
        }

        match (req.method.as_str(), req.path.as_str()) {
            // ⚠️ `/prompt` **留在这边**（⛔ 不是网页）—— 它是**自省**，
            //    没有界面也该看得到"它看到的提示词"。
            ("GET", "/prompt") => Response::text(200, self.prompt_text()),
            ("GET", "/say") => self.say_audio(req),
            ("GET", "/health") => Response::text(200, "ok\n"),
            ("POST", "/api/chat") => self.chat_json(req),
            ("POST", "/listen") => self.listen_http(req),
            ("GET", _) | ("POST", _) => Response::not_found(),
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
    /// `/listen` 的 **HTTP 壳** —— ⚠️ 只负责"读表单 + 摆 JSON"。
    ///
    /// ⭐ **逻辑全在 [`App::listen`] 里**（那个是"只出数据、不管呈现"的）。
    ///    这么切就是那一刀的意义：**换一个界面（App / 板上面板）时，这一层重写，
    ///    ⛔ 底下那层一个字都不动。**
    fn listen_http(&self, req: &Request) -> Response {
        let Some(rate) = form_get(&req.body, "rate").and_then(|r| r.trim().parse::<u32>().ok()) else {
            return Response::json(400, json_err("rate 不对（要一个整数采样率）"));
        };
        let Some(b64) = form_get(&req.body, "pcm") else {
            return Response::json(400, json_err("缺少 pcm"));
        };
        let pcm = match brain_device::b64::decode(&b64) {
            Ok(v) => v,
            Err(why) => return Response::json(400, json_err(&format!("pcm 不是合法 base64：{why}"))),
        };

        match self.listen(&pcm, rate) {
            Err(why) if why.contains("没配耳朵") => Response::json(503, json_err(&why)),
            Err(why) if why.contains("没听清") => Response::json(502, json_err(&why)),
            Err(why) => Response::json(400, json_err(&why)),
            Ok((heard, report)) => Response::json(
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
fn build_app<L: Llm, B: Body, N: Notebook>(
    persona: Persona,
    llm: L,
    body: B,
    notebook: N,
    catalog: Catalog,
) -> App<L, B, N> {
    // ⭐ **提示词和工具表一起拿** —— 用的就是同一份开关，⛔ 不可能对不上
    let b = briefing(&persona, &body.state(), &catalog, persona.can_move, &[]);
    let brain = Brain::new(llm, body, b.system, b.tools).with_notebook(notebook);
    App { persona, catalog, state: Mutex::new(State { brain, last: None }), voice: None, ear: None }
}

/// 把意图说成人话 —— ⛔ 意图是给机器的，页面上要说人话。
///
/// ⚠️⚠️ **这一页也不许认动作名** —— `core` 只认识「急停」之后，
///    这里只能**如实转述**"它要调哪个动作、带什么参数"。
///    🧪 原来这儿写着 `"robot_walk" => "走 {seconds} 秒"` —— 那是
///    **把一张身体词汇表又抄了一份**（刚搬走的那张，绕一圈又回来了）。
///    ⇒ 现在它**不认识任何动作名的意思**：写什么就显示什么。
pub fn intent_text(i: &Intent) -> String {
    match i {
        Intent::Estop => "⛔ 急停".to_string(),
        // ⭐ 意思是**场景**知道的（`Body::command`）—— 这里只说"下发了什么"
        Intent::Act { name, args } if args.is_empty() => format!("动作 → {name}"),
        Intent::Act { name, args } => {
            let shown: Vec<String> = args.iter().map(|(k, v)| format!("{k}={}", show(v))).collect();
            format!("动作 → {name}（{}）", shown.join(" "))
        }
    }
}

/// 一个参数值写成一行 —— ⚠️ **只是给人看的**，⛔ 不是给机器解析的格式。
fn show(v: &Value) -> String {
    match v {
        Value::Num(n) => format!("{n}"),
        Value::Str(s) => s.clone(),
        Value::Bool(b) => b.to_string(),
    }
}

// ─────────────────────────── 判据：**JSON 那一面** ───────────────────────────
//
// ⚠️ **网页那面的判据在 `web.rs` 里**（那一刀就是按这个切的）。
//    这一份只管：**没有界面时，这个东西还是个能用的 HTTP 大脑吗？**

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::parse_request;
    use brain_device::xiaoxiaobai_persona;
    use brain_core::port::Value;
    use brain_device::xiaoxiaobai;
    use brain_device::{FakeBody, FakeLlm};

    fn app() -> App<FakeLlm, FakeBody> {
        App::without_notebook(xiaoxiaobai_persona(), FakeLlm::say("你好呀，我是小小白。"), FakeBody::new(), xiaoxiaobai())
    }

    fn req(method: &str, path: &str) -> Request {
        parse_request(&format!("{method} {path} HTTP/1.1\r\n\r\n")).unwrap()
    }

    fn req_form(path: &str, body: &str) -> Request {
        parse_request(&format!("POST {path} HTTP/1.1\r\n\r\n{body}")).unwrap()
    }

    // ── ⭐ 这一组就是"没有界面也成立"的东西 ──

    #[test]
    fn 健康检查在() {
        assert_eq!(app().handle(&req("GET", "/health")).status, 200);
    }

    #[test]
    fn 自省在_prompt() {
        // ⚠️ `/prompt` **不是网页** —— 它是自省，没有界面也该看得到"它看到的提示词"
        let res = app().handle(&req("GET", "/prompt"));
        assert_eq!(res.status, 200);
        assert!(res.body_str().contains("[身体控制]"), "{}", res.body_str());
        assert!(res.body_str().contains("robot_walk"), "应该列工具表");
    }

    #[test]
    fn json_接口能进能出() {
        let a = App::without_notebook(
            xiaoxiaobai_persona(),
            FakeLlm::calls("robot_walk", vec![("seconds", Value::Num(2.0))]),
            FakeBody::new(),
            xiaoxiaobai(),
        );
        let res = a.handle(&req_form("/api/chat", r#"{"message":"往前走两步"}"#));

        assert_eq!(res.status, 200);
        let v = json::parse(&res.body_str()).unwrap();
        assert_eq!(v.get("reply").and_then(Json::as_str), Some("好嘞，看我的。"));
        let intents = v.get("intents").and_then(Json::as_arr).unwrap();
        assert_eq!(intents.len(), 1);
        // ⭐ 页面上说的是"下发了什么动作" —— ⚠️ **不认动作名的意思**（那是场景的事）
        let shown = intents[0].as_str().unwrap();
        assert!(shown.contains("robot_walk"), "{shown}");
        assert!(shown.contains("seconds"), "参数要带上：{shown}");
    }

    #[test]
    fn json_接口缺字段要说清() {
        let res = app().handle(&req_form("/api/chat", "{}"));
        assert_eq!(res.status, 400);
        assert!(res.body_str().contains("message"));
    }

    #[test]
    fn 没见过的路径是_404() {
        assert_eq!(app().handle(&req("GET", "/nope")).status, 404);
    }

    #[test]
    fn 奇怪的动词是_405() {
        assert_eq!(app().handle(&req("DELETE", "/health")).status, 405);
    }

    // ── ⭐⭐ 可移植性的那条判据 ──

    #[test]
    fn 关掉_web_之后_网页那几条就该不在() {
        // 🧪 `make check` 里有一段拿 `--no-default-features` 真编一遍；
        //    这条判据管的是**运行期**那一半：**没有 web feature 时它们必须 404**。
        //
        // ⚠️ 开着 `web` 时这几条**由 `web` 认领**（所以这条测试只在关掉时才有意义）——
        //    下面用 `cfg!` 把两种情形都说清，⛔ 不假装。
        let a = app();
        let claimed = ["/", "/chat", "/learn"];
        if cfg!(feature = "web") {
            // 开着：它们**不该**落到这里（`web` 先认领了）
            // ⇒ 这里能观察到的只有"`App::handle` 自己不认这几条"
            for p in claimed {
                // 走 `App::handle` 会**先问 web** —— 所以我们换个角度：
                // ⭐ 真正要钉的是"`App` 的路由表里没有它们"，
                //    靠的是 `web.rs` 那条"不许认领 App 的路由"的**反向**判据。
                let _ = p;
            }
            return;
        }
        for p in claimed {
            assert_eq!(a.handle(&req("GET", p)).status, 404, "⛔ 关掉 web 了 {p} 还在");
        }
        // ⭐ 而"大脑"那几条**照样在** —— 这就是"没有界面的 HTTP 大脑"的意思
        assert_eq!(a.handle(&req("GET", "/health")).status, 200);
        assert_eq!(a.handle(&req("GET", "/prompt")).status, 200);
    }

    // ── ⭐ 那几个"只出数据、不管呈现"的方法（SuperDuck 要拿的就是它们）──

    #[test]
    fn 喂资料_逻辑在这儿呈现不在这儿() {
        // ⭐ 这条直接调 `App::learn`（⛔ 不经任何界面）——
        //    能这么测，就说明**逻辑没缠在 UI 上**
        let path = std::env::temp_dir().join(format!("agp-app-learn-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let nb = brain_device::FileNotebook::open(&path).unwrap();
        let a = App::new(xiaoxiaobai_persona(), FakeLlm::say("好"), FakeBody::new(), nb, xiaoxiaobai());

        assert_eq!(a.stats(), (0, 0));
        assert_eq!(a.learn("保养", "每三个月上油").unwrap(), (0, 1));
        assert_eq!(a.stats(), (0, 1));

        // ⛔ 空的不许收下
        assert!(a.learn("x", "   ").is_err());
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 没配笔记本时_喂资料要明确失败() {
        assert!(app().learn("x", "y").is_err(), "⛔ 没笔记本竟然收下了");
    }

    #[test]
    fn 没配耳朵时_听要明确失败() {
        assert!(matches!(app().listen(&[0u8, 0, 1, 0], 16000), Err(ref e) if e.contains("没配耳朵")));
    }

    #[test]
    fn 听那条路_坏参数在本地就拒掉() {
        let a = app();
        // ⚠️ pcm 长度是奇数 ⇒ 16 位采样凑不齐 ⇒ 拒（⛔ 不硬凑）
        assert!(matches!(a.listen(&[0u8, 0, 1], 16000), Err(ref e) if e.contains("偶数")));
        assert!(matches!(a.listen(&[], 16000), Err(ref e) if e.contains("偶数")));
        // 采样率离谱也拒
        assert!(matches!(a.listen(&[0u8, 0], 10), Err(ref e) if e.contains("rate")));
    }

    #[test]
    fn 历史只给人话_不给_system_和_tool() {
        // ⭐ 界面要的是"人话那几条"；⛔ system / tool 混进去既乱又泄内部结构
        let a = App::without_notebook(
            xiaoxiaobai_persona(),
            FakeLlm::calls("robot_walk", vec![("seconds", Value::Num(2.0))]),
            FakeBody::new(),
            xiaoxiaobai(),
        );
        a.say("往前走两步").unwrap();

        let t = a.transcript();
        assert!(t.iter().any(|(r, s)| *r == Role::User && s == "往前走两步"), "用户那句该在");
        assert!(t.iter().any(|(r, _)| *r == Role::Assistant), "回复该在");
        assert!(!t.iter().any(|(r, _)| *r == Role::System), "⛔ system 混进来了");
        assert!(!t.iter().any(|(r, _)| *r == Role::Tool), "⛔ tool 混进来了");
    }

    #[test]
    fn 嗓子耳朵有没有_界面要问得到() {
        // ⭐ 界面据此决定**给不给**按钮（⛔ 不给一个点了报错的按钮）
        let a = app();
        assert!(!a.has_voice());
        assert!(!a.has_ear());
    }

    #[test]
    fn 上一轮报告拿得到() {
        let a = App::without_notebook(
            xiaoxiaobai_persona(),
            FakeLlm::calls("robot_walk", vec![("seconds", Value::Num(2.0))]),
            FakeBody::new(),
            xiaoxiaobai(),
        );
        assert!(a.last_report().is_none());
        a.say("走两步").unwrap();
        assert_eq!(a.last_report().unwrap().intents.len(), 1);
    }
}
