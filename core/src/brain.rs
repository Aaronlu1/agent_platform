//! 调度循环：一轮问答里，模型要调工具就调，直到它不再要工具。
//!
//! ⭐ 这是"**想**"的那一半。它**不认识**大模型是谁、身体是什么 ——
//!    全靠 [`crate::port::Llm`] 和 [`crate::port::Body`] 两个接口。

use crate::port::{Body, BodyState, Intent, Llm, LlmOutcome, Msg, Notebook, NoNotebook, Role, ToolCall, ToolSpec};
use crate::tools::{self, Action};

/// 一轮里最多让模型调几次工具。
///
/// ⚠️ 必须有上限：模型可以一直要工具，**没有上限就是死循环**。
pub const MAX_ROUNDS: usize = 4;

/// 一次 `recall` 最多回几条。
///
/// ⚠️ 要有上限：全塞回去会把提示词撑爆（而且塞太多反而干扰判断）。
pub const RECALL_K: usize = 4;

/// 一轮做完了，发生了什么 —— 给人看、也给判据断言。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnReport {
    /// 模型最后说的话。
    pub reply: String,
    /// ⭐⭐ **模型这一轮调了哪些工具**（按顺序，**带参数**）。
    ///
    /// ⚠️ 它是"**它做了什么**"的直接记录 —— 而 [`TurnReport::intents`] 只是
    ///    **其中一类**工具的结果（动身体那些）。
    ///    ⇒ ⭐ **评测要看这一条**：`memory_save` / `recall` 不产生意图，
    ///      光看 `intents` **看不见它们**（而那正是"嘴上说记住了 vs 真记了"的分水岭）。
    ///    ⚠️ 带参数是因为判据要查"**vx 填的是不是正数**"这类 —— 光有名字查不了。
    pub called: Vec<ToolCall>,
    /// ⭐ 真正**下发成功**的意图（按顺序）。
    pub intents: Vec<Intent>,
    /// 被拒掉的 —— ⚠️ **分两种，都记在这儿**：
    /// 安全门拒的（工具名/参数不合法）· 小脑拒的（它有自己的闸）。
    /// 两者的**原因都原样留着** —— 同 radxa_platform 那条日志准则：
    /// "想说可能时，必须基于观察到的行为"。
    pub refused: Vec<String>,
    /// 实际用了几轮。
    pub rounds: usize,
}

/// 大脑：一个调度循环 + 对话历史。
///
/// ⭐ 三个接口：**会思考的**（[`Llm`]）· **能动身体的**（[`Body`]）· **能记事的**（[`Notebook`]）。
///    最后一个有**默认类型**（[`NoNotebook`]），所以只要不记事，`Brain<L, B>` 这种写法照样成立。
pub struct Brain<L: Llm, B: Body, N: Notebook = NoNotebook> {
    llm: L,
    body: B,
    notebook: N,
    msgs: Vec<Msg>,
    tools: Vec<ToolSpec>,
    max_rounds: usize,
}

impl<L: Llm, B: Body> Brain<L, B, NoNotebook> {
    /// ⭐ **不记事**的那个（默认）。
    ///
    /// ⚠️ 为什么 `new` 只挂在这一个具体类型上（而不是做成泛型 + 默认类型参数）：
    ///    🧪 **Rust 的默认类型参数不参与推断** ——
    ///    写成泛型的话 `Brain::new(llm, body, "…")` 会因为"N 是谁"而歧义，
    ///    于是每个调用点都得手写 `Brain::<_, _, NoNotebook>::new`。不难看死。
    ///    ⇒ 挂在具体类型上，`Brain::new(…)` 就能推出来；
    ///      要记事再 `.with_notebook(nb)`（它会**换掉类型**）。
    ///
    /// ⚠️⚠️ **`tools` 必须显式给** —— 🧪 以前这里写的是 `tools::TOOLS.to_vec()`
    ///    （一张**写死在 core 里的工具表**，里面是"双足 + 双臂"那个身体的词汇）。
    ///    ⇒ ⭐ 现在**平台没有一个默认的身体**：不给你工具，它就一个动作也不会做。
    ///    原因见 [`crate::tools`] 的模块注释（"场景假设混进了平台层"）。
    pub fn new(llm: L, body: B, system: impl Into<String>, tools: Vec<ToolSpec>) -> Self {
        Self {
            llm,
            body,
            notebook: NoNotebook,
            msgs: vec![Msg::system(system)],
            tools,
            max_rounds: MAX_ROUNDS,
        }
    }
}

impl<L: Llm, B: Body, N: Notebook> Brain<L, B, N> {
    /// ⭐ 换一个笔记本（要落盘的那种）—— ⚠️ **这会改变类型**（`Brain<L,B,NoNotebook>` → `Brain<L,B,N>`）。
    ///
    /// ⚠️ 必须**显式**给 —— ⛔ 不静默拿一个默认的。
    ///    不给的话 [`NoNotebook`] 会在**用的时候**明确报"没配"，
    ///    ⛔ 而不是假装记下了。
    pub fn with_notebook<N2: Notebook>(self, notebook: N2) -> Brain<L, B, N2> {
        Brain {
            llm: self.llm,
            body: self.body,
            notebook,
            msgs: self.msgs,
            tools: self.tools,
            max_rounds: self.max_rounds,
        }
    }

    pub fn with_max_rounds(mut self, n: usize) -> Self {
        self.max_rounds = n.max(1);
        self
    }

    /// 身体（只读）—— 判据要用它断言"到底下发了什么"。
    pub fn body(&self) -> &B {
        &self.body
    }

    /// 大模型那一头（只读）—— 判据要用它断言"**提示词真的送出去了**"。
    pub fn llm(&self) -> &L {
        &self.llm
    }

    /// 笔记本（只读）—— 组装提示词时要把记忆带进去。
    pub fn notebook(&self) -> &N {
        &self.notebook
    }

    /// 笔记本（可写）—— 换实现、直接记东西用。
    pub fn notebook_mut(&mut self) -> &mut N {
        &mut self.notebook
    }

    /// 当前这一整份对话（只读）。
    pub fn messages(&self) -> &[Msg] {
        &self.msgs
    }

    /// ⭐⭐ **只清对话，别的不动** —— 评测要"一条用例一个干净的对话"。
    ///
    /// ⚠️ **不这么做的话评测会被污染**：第二条用例会看到第一条的上下文，
    ///    于是同一个模型在"单独问"和"接着问"下给出**不同的行为** ——
    ///    而你会把那个差别**算到模型头上**（其实是评测器自己造成的）。
    ///
    /// ⚠️ **笔记本不清**（`remember` 那些留着）—— 那是"它的长期状态"，
    ///    真实使用里也不会每句话就忘光。
    pub fn reset_conversation(&mut self, system: impl Into<String>) {
        self.msgs = vec![Msg::system(system)];
    }

    /// ⭐ 换掉 system 提示词 —— **机器人状态会变（模式/电量），提示词要跟着刷**。
    ///
    /// ⚠️ 只动 `msgs[0]`：**对话本身一个字都不碰**
    ///    （用户说过什么、模型回过什么，都留着）。
    /// ⛔ 也不清空历史 —— 那是 `Brain` 的职责之外的事（要重开就换一个 `Brain`）。
    pub fn refresh_system(&mut self, system: impl Into<String>) {
        let text = system.into();
        match self.msgs.first_mut() {
            Some(m) if m.role == Role::System => m.text = text,
            // 理论上到不了这儿（构造时就放了一条 system）。
            // 真到了就补齐 —— ⛔ 大脑里 panic 是不能接受的。
            _ => self.msgs.insert(0, Msg::system(text)),
        }
    }

    /// 身体（可写）—— 换实现、改配置用。
    pub fn body_mut(&mut self) -> &mut B {
        &mut self.body
    }

    /// 当前小脑报上来的状态（供提示词组装用）。
    pub fn body_state(&self) -> BodyState {
        self.body.state()
    }

    /// 给模型看的工具表（可能被开关裁过）。
    pub fn tools(&self) -> &[ToolSpec] {
        &self.tools
    }

    /// 说一句，走完一整轮。
    ///
    /// ⚠️ 返回 `Err` 只有一种情况：**大模型那边错了**（网络、鉴权、限流）。
    ///    工具被拒 / 小脑拒绝**都不是** `Err` —— 它们要**变成话回给模型**，
    ///    让它自己知道没做成（而不是让整轮对话崩掉）。
    pub fn turn(&mut self, user_text: &str) -> Result<TurnReport, String> {
        self.msgs.push(Msg::user(user_text));

        let mut report = TurnReport::default();

        for round in 1..=self.max_rounds {
            report.rounds = round;

            let LlmOutcome { text, calls } = self.llm.chat(&self.msgs, &self.tools)?;

            if !text.is_empty() {
                report.reply = text.clone();
            }

            // 不要工具了 ⇒ 这轮结束
            if calls.is_empty() {
                if !text.is_empty() {
                    self.msgs.push(Msg::assistant(text));
                }
                return Ok(report);
            }

            // ⭐ 把"这一轮要调哪些工具"**记进对话** ——
            //    下面的 tool 结果要指回这里，否则协议上对不上号。
            //    ⚠️ 即使 text 是空的也要记（模型常常先调工具再说话）。
            self.msgs.push(Msg::assistant_calling(text, calls.clone()));

            for call in &calls {
                // ⭐ 先记下"它调了什么" —— 不管成没成（⛔ 被拒的也算它做过，
                //    评测要据此说"它试了但被挡了"，而不是"它没试"）
                report.called.push(call.clone());

                let back = match tools::action_of(&self.tools, call) {
                    // ① 安全门拒了
                    Err(why) => {
                        report.refused.push(format!("{}：{why}", call.name));
                        format!("拒绝了：{why}")
                    }

                    // ② 只读
                    Ok(Action::ReadStatus) => {
                        let s = self.body.state();
                        format!("运动模式 {}；电量 {:.2} V", s.mode, s.battery_v)
                    }

                    // ③ 动身体
                    Ok(Action::Act(intent)) => match self.body.command(&intent) {
                        Ok(()) => {
                            report.intents.push(intent);
                            "已下发".to_string()
                        }
                        Err(why) => {
                            report.refused.push(format!("{}：{why}", call.name));
                            format!("小脑拒绝了：{why}")
                        }
                    },

                    // ④ 记一条
                    Ok(Action::Remember) => {
                        let text = call.text("text").unwrap_or("").to_string();
                        match self.notebook.remember(&text) {
                            Ok(()) => format!("记下了：{text}"),
                            Err(why) => {
                                report.refused.push(format!("{}：{why}", call.name));
                                format!("没记下来：{why}")
                            }
                        }
                    }

                    // ⑤ 查
                    Ok(Action::Recall) => {
                        let q = call.text("query").unwrap_or("").to_string();
                        match self.notebook.find(&q, RECALL_K) {
                            // ⭐ **查不到就明说查不到** —— 这句是回给模型的，
                            //    说清楚才不至于让它凭印象编一个
                            Ok(hits) if hits.is_empty() => {
                                format!("没查到和「{q}」相关的（记忆和知识库里都没有）")
                            }
                            Ok(hits) => hits
                                .iter()
                                .map(|n| format!("[{}] {}", n.source.label(), n.text))
                                .collect::<Vec<_>>()
                                .join("\n"),
                            Err(why) => {
                                report.refused.push(format!("{}：{why}", call.name));
                                format!("查不了：{why}")
                            }
                        }
                    }
                };
                self.msgs.push(Msg::tool_result(&call.id, back));
            }
        }

        // 轮次用完了模型还在要工具 —— 如实说，⛔ 不假装做完了
        report.refused.push(format!("超过 {MAX_ROUNDS} 轮还在要工具，停下了"));
        Ok(report)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::{Param, ParamKind, ToolCall, ToolKind, ToolSpec, Value};

    /// 一个最小的假大脑，专门用来测**调度循环本身**（device/ 里那个是给端到端用的）。
    #[derive(Default)]
    struct StubLlm {
        out: Vec<LlmOutcome>,
        seen_tools: usize,
    }
    impl Llm for StubLlm {
        fn chat(&mut self, _m: &[Msg], t: &[ToolSpec]) -> Result<LlmOutcome, String> {
            self.seen_tools = t.len();
            Ok(if self.out.is_empty() { LlmOutcome::default() } else { self.out.remove(0) })
        }
    }

    #[derive(Default)]
    struct StubBody {
        got: Vec<Intent>,
        refuse: bool,
    }
    impl Body for StubBody {
        fn state(&self) -> BodyState {
            BodyState { mode: "stand".into(), battery_v: 7.4 }
        }
        fn command(&mut self, i: &Intent) -> Result<(), String> {
            if self.refuse {
                return Err("电量太低".into());
            }
            self.got.push(i.clone());
            Ok(())
        }
    }

    fn call(name: &str) -> LlmOutcome {
        LlmOutcome {
            text: String::new(),
            calls: vec![ToolCall::new(name).arg("seconds", Value::Num(2.0)).arg("vx", Value::Num(0.5))],
        }
    }

    // ── ⚠️ **判据用的**工具表 —— ⛔ 它不在 `core` 的非测试代码里 ──
    //    （那正是这一刀的目的：core 自己**一个默认身体都没有**）
    const T_WALK: ToolSpec = ToolSpec {
        name: "robot_walk",
        desc: "走一段",
        params: &[
            Param { name: "vx", desc: "多快", kind: ParamKind::Num { min: -1.0, max: 1.0 }, required: false },
            Param { name: "seconds", desc: "多久", kind: ParamKind::Num { min: 0.5, max: 10.0 }, required: true },
        ],
        kind: ToolKind::Body,
        estop: false,
    };
    const T_STOP: ToolSpec =
        ToolSpec { name: "robot_stop", desc: "停", params: &[], kind: ToolKind::Body, estop: false };
    const T_TOOLS: &[ToolSpec] = &[T_WALK, T_STOP];

    /// ⭐ **交给 `Brain` 的那一份** —— ⛔ 不给默认的（不给就一个动作都不会做）。
    fn tools() -> Vec<ToolSpec> {
        T_TOOLS.to_vec()
    }

    #[test]
    fn 工具表是交出去的() {
        let llm = StubLlm { out: vec![LlmOutcome::default()], seen_tools: 0 };
        let mut b = Brain::new(llm, StubBody::default(), "你是小小白。", tools());
        b.turn("你好").unwrap();
        // ⭐ 交出去的**就是给进来的那一份** —— core 自己不会添任何工具
        assert_eq!(b.tools().iter().map(|t| t.name).collect::<Vec<_>>(), vec!["robot_walk", "robot_stop"]);
    }

    #[test]
    fn 模型不要工具就直接结束() {
        let llm = StubLlm { out: vec![LlmOutcome { text: "你好呀".into(), calls: vec![] }], seen_tools: 0 };
        let mut b = Brain::new(llm, StubBody::default(), "s", tools());
        let r = b.turn("你好").unwrap();
        assert_eq!(r.reply, "你好呀");
        assert_eq!(r.rounds, 1);
        assert!(r.intents.is_empty());
    }

    #[test]
    fn 小脑拒绝也要变回话给模型_而不是整轮崩掉() {
        let llm = StubLlm { out: vec![call("robot_walk")], seen_tools: 0 };
        let mut b = Brain::new(llm, StubBody { got: vec![], refuse: true }, "s", tools());
        let r = b.turn("往前走两步").unwrap(); // ⭐ 不是 Err
        assert!(r.intents.is_empty());
        assert_eq!(r.refused, vec!["robot_walk：电量太低".to_string()]);
    }

    #[test]
    fn 刷新提示词不动对话() {
        let llm = StubLlm { out: vec![LlmOutcome { text: "好".into(), calls: vec![] }], seen_tools: 0 };
        let mut b = Brain::new(llm, StubBody::default(), "旧提示词", tools());
        b.turn("你好").unwrap();
        let before = b.messages().len();

        b.refresh_system("新提示词");

        assert_eq!(b.messages().len(), before, "⛔ 刷新提示词不该动对话");
        assert_eq!(b.messages()[0].role, Role::System);
        assert_eq!(b.messages()[0].text, "新提示词");
        assert!(
            b.messages().iter().any(|m| m.role == Role::User && m.text == "你好"),
            "⛔ 用户说过的话被弄丢了"
        );
    }

    #[test]
    fn 模型一直要工具会被上限拦住() {
        // 每轮都要同一个工具，永远不要停
        let llm = StubLlm { out: vec![call("robot_stop"); 8], seen_tools: 0 };
        let mut b = Brain::new(llm, StubBody::default(), "s", tools());
        let r = b.turn("转圈").unwrap();
        assert_eq!(r.rounds, MAX_ROUNDS);
        assert!(r.refused.iter().any(|s| s.contains("还在要工具")));
    }
}
