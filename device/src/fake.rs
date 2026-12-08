//! 假大脑 / 假躯体 —— ⭐ 本工程的**地基判据**就架在这两个上面。
//!
//! > **不联网、不用密钥、不上板**：整条「说话 → 工具 → 意图」链路能在宿主机上 `cargo test`。
//!
//! ⚠️ 它的分量和 `radxa_platform` 的假躯体一样：
//!    它把「提示词 / 工具表 / 规划」这一大块，**从"只能上板试"变成"宿主机上可回归"**。
//!
//! ⛔ **两个假实现都不许"猜"**：
//! - `FakeLlm` 只吐**你脚本里写好的**东西，脚本用完就吐空 —— ⛔ 不自己编一个回答
//! - `FakeBody` 只**记账**，不做任何解释 —— 它记的就是判据要断言的那个真相
//!
//! ⚠️ **"这个身体会什么"（那份场景目录）⛔ 不在这个文件里** —— 🧪 2026-12-07 搬去了
//!    [`crate::scenario`]（那儿摆着两份样例：小小白 / microduck）。
//!    ⭐ 理由：那是**场景**的东西，而这里只管"**替身**"（假大脑 · 假躯体）。

use std::collections::VecDeque;

use brain_core::port::{Body, BodyState, Intent, Llm, LlmOutcome, Msg, Role, Session, SessionEvent, ToolCall, ToolSpec, Value};

// ─────────────────────────── 假大脑 ───────────────────────────

/// 脚本化的 LLM：喂进去一串"它该怎么回答"，它按顺序吐出来。
///
/// ⚠️ 脚本用完了就吐**空产出**（不说话、不调工具）—— 于是调度循环自然结束。
///    ⛔ 不是吐一个"我不知道"（那是编的）。
#[derive(Debug, Default)]
pub struct FakeLlm {
    script: VecDeque<LlmOutcome>,
    /// 被问过几次 —— 判据用它断言"没有多余的一轮"。
    pub turns: usize,
    /// ⭐ 它每次被问时**看到的那一整份对话**（含 system 提示词）——
    /// 判据用它断言"提示词真的送出去了、而且带上了机器人状态"。
    pub seen: Vec<Vec<Msg>>,
    /// 回声模式（见 [`FakeLlm::echo`]）。
    echo: bool,
}

impl FakeLlm {
    pub fn new(script: Vec<LlmOutcome>) -> Self {
        Self { script: script.into(), turns: 0, seen: Vec::new(), echo: false }
    }

    /// ⭐ 一个**只会重复你说的话**的假大脑 —— 专门用来验**管道通不通**
    /// （网页能不能提交、提示词有没有刷新、历史留没留住）。
    ///
    /// ⛔ **它不是智能** —— 回的话前面顶着「（假大脑回声）」，
    ///    免得有人（包括三个月后的你）把它当成真回答。
    pub fn echo() -> Self {
        Self { echo: true, ..Self::default() }
    }

    /// 一轮只回话、不动身体（模拟"聊两句"）。
    pub fn say(text: &str) -> Self {
        Self::new(vec![LlmOutcome { text: text.to_string(), calls: Vec::new() }])
    }

    /// 一轮调一个工具，然后回一句话（模拟最常见的形状）。
    pub fn calls(name: &str, args: Vec<(&str, Value)>) -> Self {
        Self::calls_then(name, args, "好嘞，看我的。")
    }

    /// 同上，但**第二句由你给**。
    ///
    /// ⭐ 负向场景用它：让模型在**收到拒绝之后改口**（"哎呀，这个我做不了"）——
    ///    这样演示里读得出来「被拒 → 变回话给模型 → 模型改口」这条机制，
    ///    ⛔ 而不是"嘴上说好嘞、身体没动"那种看着像 bug 的形状。
    pub fn calls_then(name: &str, args: Vec<(&str, Value)>, reply: &str) -> Self {
        let mut call = ToolCall::new(name);
        for (k, v) in args {
            call = call.arg(k, v);
        }
        Self::new(vec![
            LlmOutcome { text: String::new(), calls: vec![call] },
            LlmOutcome { text: reply.to_string(), calls: Vec::new() },
        ])
    }

    /// 一轮里同时调好几个工具。
    pub fn multi(calls: Vec<ToolCall>) -> Self {
        Self::new(vec![
            LlmOutcome { text: String::new(), calls },
            LlmOutcome { text: "都办好了。".to_string(), calls: Vec::new() },
        ])
    }

    /// 每轮都要工具、永远不要停 —— 专门用来测**轮次上限**。
    pub fn stuck(name: &str, rounds: usize) -> Self {
        Self::new((0..rounds).map(|_| LlmOutcome { text: String::new(), calls: vec![ToolCall::new(name)] }).collect())
    }
}

impl Llm for FakeLlm {
    fn chat(&mut self, msgs: &[Msg], _tools: &[ToolSpec]) -> Result<LlmOutcome, String> {
        self.turns += 1;
        self.seen.push(msgs.to_vec());

        if self.echo {
            let last = msgs
                .iter()
                .rev()
                .find(|m| m.role == Role::User)
                .map(|m| m.text.clone())
                .unwrap_or_default();
            return Ok(LlmOutcome { text: format!("（假大脑回声）{last}"), calls: Vec::new() });
        }

        Ok(self.script.pop_front().unwrap_or_default())
    }
}

// ─────────────────────────── 假躯体 ───────────────────────────

/// 假躯体：把收到的意图**按顺序记下来**，供判据断言。
#[derive(Debug, Default)]
pub struct FakeBody {
    /// ⭐ 真正下发成功的意图 —— **判据就断言这个**。
    pub intents: Vec<Intent>,
    /// 设成 `Some(原因)` 就模拟"小脑拒绝"（比如电量低）。
    pub refuse: Option<String>,
}

impl FakeBody {
    pub fn new() -> Self {
        Self::default()
    }

    /// 一个会拒绝的小脑。
    pub fn refusing(why: &str) -> Self {
        Self { intents: Vec::new(), refuse: Some(why.to_string()) }
    }
}

impl Body for FakeBody {
    fn state(&self) -> BodyState {
        // ⚠️ 固定值 —— 判据要能复现，假实现**不许**有随机性。
        BodyState { mode: "stand".to_string(), battery_v: 7.4 }
    }

    fn command(&mut self, intent: &Intent) -> Result<(), String> {
        // ⛔ 急停连"假的小脑"都不许挡 —— 这条要能在判据里钉住。
        if let Some(why) = &self.refuse {
            if !matches!(intent, Intent::Estop) {
                return Err(why.clone());
            }
        }
        self.intents.push(intent.clone());
        Ok(())
    }
}


// ─────────────────────── ⭐ 假会话（realtime 那条的替身）───────────────────────
//
// ⚠️ 它替的是 [`brain_core::port::Session`]（那条**持续双向**的语音会话）——
//    和 `FakeLlm`/`FakeBody` 一样的道理：**脚本里写死的**东西，⛔ 不自己编、⛔ 不联网。
//
// ⭐ 为什么要它：`App` 那层要能**脱机**验"换了那条路之后行为对不对"。

/// ⭐ **假的会话** —— 事件序列是**你脚本里写好的**，它按顺序吐出来。
///
/// ⚠️ 它**只吐事件**、⛔ 不留"我收到了什么"那种账 —— 因为"灌进去了没有"由**回声**证明：
///    这一轮的 `Heard`/`Spoken`/`Audio` **出得来**，就说明音频和循环真的走过了。
///
/// ⭐⭐ **它有一道"没喂过就不吐"的闸**（`fed` 那格）—— ⚠️ 这不是为了好玩：
///    真的那条会话就是这样（**你不说话它不答**）。⛔ 少了这道闸，
///    "一条会话能不能**连着聊**两轮"那种判据就会**假过**（脚本里的事件会自己往外冒）。
pub struct FakeSession {
    events: VecDeque<SessionEvent>,
    /// ⭐ 这一轮里被喂过没有（⚠️ 上一轮 `Done` 之后要**重新等喂**）
    fed: bool,
    /// ⚠️ `close()` 之后就没有下一轮了（同真那条：管子都收掉了）
    open: bool,
}

/// 一轮的事件：听到 → 要说 → 一段音频 → 完。
fn turn_events(heard: &str, spoken: &str, audio_samples: usize) -> Vec<SessionEvent> {
    vec![
        SessionEvent::Heard(heard.to_string()),
        SessionEvent::Spoken(spoken.to_string()),
        SessionEvent::Audio(vec![7; audio_samples]),
        SessionEvent::Done,
    ]
}

impl FakeSession {
    pub fn new(events: Vec<SessionEvent>) -> Self {
        Self { events: events.into(), fed: false, open: true }
    }

    /// ⭐ 造一条**完整的一轮**：听到 X · 说 Y · 一段音频 · 说完。
    pub fn one_turn(heard: &str, spoken: &str, audio_samples: usize) -> Self {
        Self::new(turn_events(heard, spoken, audio_samples))
    }

    /// ⭐⭐ 造**两轮**（同一个会话里的）—— ⚠️ 用它验的是"**第二轮也得收得到**"：
    ///    ⛔ 收不到，就说明又写死在一问一答上了（同 `docs/实时语音-方案.md` §4 那句）。
    pub fn two_turns(h1: &str, s1: &str, n1: usize, h2: &str, s2: &str, n2: usize) -> Self {
        let mut ev = turn_events(h1, s1, n1);
        ev.extend(turn_events(h2, s2, n2));
        Self::new(ev)
    }
}

impl Session for FakeSession {
    fn send_audio(&mut self, pcm: &[i16]) -> Result<(), String> {
        if !self.open {
            return Err("这条假会话已经关了".to_string());
        }
        if !pcm.is_empty() {
            self.fed = true; // ⭐ 喂过才算"这一轮开始了"
        }
        Ok(())
    }

    fn next_event(&mut self, _wait_ms: u64) -> Result<Option<SessionEvent>, String> {
        // ⚠️ **没喂过就不吐**（同真那条会话：你不说话它不答）；关了更不吐
        if !self.open || !self.fed {
            return Ok(None);
        }
        let ev = self.events.pop_front();
        if matches!(ev, Some(SessionEvent::Done)) {
            self.fed = false; // ⭐ 一轮完了 ⇒ 等下一次喂
        }
        Ok(ev)
    }

    fn close(&mut self) -> Result<(), String> {
        self.open = false;
        Ok(())
    }
}
