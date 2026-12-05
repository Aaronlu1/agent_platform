//! 调度循环：一轮问答里，模型要调工具就调，直到它不再要工具。
//!
//! ⭐ 这是"**想**"的那一半。它**不认识**大模型是谁、身体是什么 ——
//!    全靠 [`crate::port::Llm`] 和 [`crate::port::Body`] 两个接口。

use crate::port::{Body, BodyState, Intent, Llm, LlmOutcome, Msg, Role, ToolSpec};
use crate::tools::{self, Action};

/// 一轮里最多让模型调几次工具。
///
/// ⚠️ 必须有上限：模型可以一直要工具，**没有上限就是死循环**。
pub const MAX_ROUNDS: usize = 4;

/// 一轮做完了，发生了什么 —— 给人看、也给判据断言。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TurnReport {
    /// 模型最后说的话。
    pub reply: String,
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
pub struct Brain<L: Llm, B: Body> {
    llm: L,
    body: B,
    msgs: Vec<Msg>,
    tools: Vec<ToolSpec>,
    max_rounds: usize,
}

impl<L: Llm, B: Body> Brain<L, B> {
    pub fn new(llm: L, body: B, system: impl Into<String>) -> Self {
        Self {
            llm,
            body,
            msgs: vec![Msg::system(system)],
            tools: tools::TOOLS.to_vec(),
            max_rounds: MAX_ROUNDS,
        }
    }

    /// ⭐ 换一份工具表（用 [`tools::enabled`] 裁过的）。
    ///
    /// ⚠️ **必须和提示词用的是同一份** —— 提示词写着"你可以走路"、
    ///    工具表里却没有 = 模型会开始编。判据在 `step3.rs` 里钉着。
    pub fn with_tools(mut self, tools: Vec<ToolSpec>) -> Self {
        self.tools = tools;
        self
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

    /// 当前这一整份对话（只读）。
    pub fn messages(&self) -> &[Msg] {
        &self.msgs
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
                let back = match tools::action_of(call) {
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
                    Ok(Action::Move(intent)) => match self.body.command(&intent) {
                        Ok(()) => {
                            report.intents.push(intent);
                            "已下发".to_string()
                        }
                        Err(why) => {
                            report.refused.push(format!("{}：{why}", call.name));
                            format!("小脑拒绝了：{why}")
                        }
                    },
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
    use crate::port::{ToolCall, Value};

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

    #[test]
    fn 工具表是交出去的() {
        let llm = StubLlm { out: vec![LlmOutcome::default()], seen_tools: 0 };
        let mut b = Brain::new(llm, StubBody::default(), "你是小小白。");
        b.turn("你好").unwrap();
        assert!(b.tools().len() >= 5);
    }

    #[test]
    fn 模型不要工具就直接结束() {
        let llm = StubLlm { out: vec![LlmOutcome { text: "你好呀".into(), calls: vec![] }], seen_tools: 0 };
        let mut b = Brain::new(llm, StubBody::default(), "s");
        let r = b.turn("你好").unwrap();
        assert_eq!(r.reply, "你好呀");
        assert_eq!(r.rounds, 1);
        assert!(r.intents.is_empty());
    }

    #[test]
    fn 小脑拒绝也要变回话给模型_而不是整轮崩掉() {
        let llm = StubLlm { out: vec![call("robot_walk")], seen_tools: 0 };
        let mut b = Brain::new(llm, StubBody { got: vec![], refuse: true }, "s");
        let r = b.turn("往前走两步").unwrap(); // ⭐ 不是 Err
        assert!(r.intents.is_empty());
        assert_eq!(r.refused, vec!["robot_walk：电量太低".to_string()]);
    }

    #[test]
    fn 刷新提示词不动对话() {
        let llm = StubLlm { out: vec![LlmOutcome { text: "好".into(), calls: vec![] }], seen_tools: 0 };
        let mut b = Brain::new(llm, StubBody::default(), "旧提示词");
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
        let mut b = Brain::new(llm, StubBody::default(), "s");
        let r = b.turn("转圈").unwrap();
        assert_eq!(r.rounds, MAX_ROUNDS);
        assert!(r.refused.iter().any(|s| s.contains("还在要工具")));
    }
}
