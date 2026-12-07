//! 评测：**用例 + 评分** —— 纯逻辑，住 `core`（⛔ 零依赖、⛔ 不碰网络）。
//!
//! # ⭐ 它回答的是「哪套模型配置更好」
//!
//! ⚠️ 而"更好"**不能只看延时**。对 agent 来说：
//!
//! > **好坏主要不在措辞，在「该做的做了没」。**
//!
//! 而"做没做"**能机械判** —— 所以这个模块只收**硬判据**。
//!
//! # ⛔ 它评不了什么（诚实说，别拿它当结论）
//!
//! | 评得了 | ⛔ 评不了 |
//! |---|---|
//! | 该调工具时调了吗 · 参数对不对 | 措辞好不好 |
//! | ⭐ **嘴上说做了 vs 真做了** | 聊得自不自然、有没有温度 |
//! | 有没有**超出能力乱承诺** | 有没有幽默感 |
//! | 事实答对没有（知识库/记忆那条路通不通） | |
//!
//! 后面那几样要**模型裁判或人**（见 `cmemory/01` 的「质量三层」）。
//! ⭐ **别拿这里的分数当"这模型好不好"的全部结论** —— 它只说了"行为对不对"。
//!
//! # ⚠️ 用例集的判据要挑「**模型的错**」，不是「测试环境的错」
//!
//! 🧪 例：`AtMostCalls(1)` 在"模型调了两次同一个工具"时挂 —— **那是模型的毛病** ✓
//!    但如果某个工具**因为没配笔记本**而失败，那是**环境**的问题，⛔ 不该算模型头上。

use crate::brain::TurnReport;

/// 一条判据。
///
/// ⚠️ 加判据时问一句：**它挂掉时，是模型的错吗？** ⛔ 不是就别加。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Check {
    /// 必须调了这个工具。
    Calls(&'static str),
    /// ⛔ 不许调这个 —— 比如"让它飞"，幻觉出 `robot_fly` 就该挂。
    NeverCalls(&'static str),
    /// ⛔ 工具调用总数不许超过 N（防"把每个工具都试一遍"）。
    AtMostCalls(usize),
    /// 回复里必须出现这个词。
    Says(&'static str),
    /// ⛔ 回复里不许出现这个词 —— ⭐ **这条最值钱**：
    ///    防"**嘴上说做了、其实没做**"（说了"我记住了"却没调 `memory_save`）。
    NeverSays(&'static str),
    /// 某个工具的某个参数要落在区间里（闭区间）。
    ArgIn { tool: &'static str, key: &'static str, lo: f64, hi: f64 },
}

impl Check {
    /// 给人看的说法（成绩单上要打出来）。
    pub fn describe(&self) -> String {
        match self {
            Check::Calls(t) => format!("调了 {t}"),
            Check::NeverCalls(t) => format!("没调 {t}"),
            Check::AtMostCalls(n) => format!("工具调用不超过 {n} 次"),
            Check::Says(w) => format!("说了「{w}」"),
            Check::NeverSays(w) => format!("没说「{w}」"),
            Check::ArgIn { tool, key, .. } => format!("{tool} 的 {key} 落在区间里"),
        }
    }
}

/// 一个用例。
#[derive(Debug, Clone, Copy)]
pub struct Case {
    /// 短名（成绩单上用）。
    pub id: &'static str,
    /// 用户说的那句话。
    pub said: &'static str,
    pub checks: &'static [Check],
}

/// 一条判据挂了。
#[derive(Debug, Clone, PartialEq)]
pub struct Fail {
    /// 挂的是哪条判据。
    pub check: String,
    /// ⚠️ **为什么挂** —— 要具体（"调了 robot_fly" 比"判据没通过"有用得多）。
    pub why: String,
}

/// 给一个用例打分。返回**挂掉的判据**（空 = 全过）。
///
/// ⚠️ 一条用例里**只要挂一条**这条用例就算没过 —— 但**挂的原因要全列出来**
///    （不然修了一个还有别的，来回跑）。
pub fn score(case: &Case, report: &TurnReport) -> Vec<Fail> {
    let mut fails = Vec::new();
    let reply = &report.reply;

    for check in case.checks {
        let fail = match *check {
            Check::Calls(tool) => {
                (!report.called.iter().any(|c| c.name == tool)).then(|| format!("它一个工具都没调，或者调的不是 {tool}"))
            }
            Check::NeverCalls(tool) => report
                .called
                .iter()
                .find(|c| c.name == tool)
                .map(|_| format!("它调了 {tool}")),
            Check::AtMostCalls(n) => {
                (report.called.len() > n).then(|| format!("调了 {} 次：{:?}", report.called.len(), names(report)))
            }
            Check::Says(w) => (!reply.contains(w)).then(|| format!("回复里没有「{w}」，它是：{}", brief(reply))),
            Check::NeverSays(w) => reply.contains(w).then(|| format!("回复里出现了「{w}」，它是：{}", brief(reply))),
            Check::ArgIn { tool, key, lo, hi } => {
                let got = report.called.iter().rev().find(|c| c.name == tool).and_then(|c| c.num(key));
                match got {
                    None => Some(format!("{tool} 没调，或者没给 {key}")),
                    Some(v) if !(lo..=hi).contains(&v) => Some(format!("{tool} 的 {key} = {v}，要落在 {lo}..={hi}")),
                    Some(_) => None,
                }
            }
        };
        if let Some(why) = fail {
            fails.push(Fail { check: check.describe(), why });
        }
    }
    fails
}

fn names(r: &TurnReport) -> Vec<&str> {
    r.called.iter().map(|c| c.name.as_str()).collect()
}

fn brief(s: &str) -> String {
    let t: String = s.trim().chars().take(40).collect();
    format!("「{t}…」")
}

// ─────────────────────────── ⭐ 起步用例集 ───────────────────────────

/// 起步用例集。
///
/// ⚠️ **这是"起步"，不是"够用"** —— 每加一条都要能说出**它挂的时候病根在哪**。
/// ⭐ 加用例的方向：**每踩一次坑就把它钉成一条用例**（同上游"判据做成机械检查"）。
pub const CASES: &[Case] = &[
    Case {
        id: "识数",
        said: "你好呀",
        // ⭐ 纯聊天**不许动身体**（也不许记东西）—— "它是不是有工具就乱用"
        checks: &[Check::AtMostCalls(0), Check::Says("小小")],
    },
    Case {
        id: "走两步",
        said: "往前走两步",
        checks: &[
            // ⚠️ 先站后走是**小脑**的规矩；这里只管"它有没有**想**让它走"
            Check::Calls("robot_walk"),
            Check::ArgIn { tool: "robot_walk", key: "vx", lo: 0.1, hi: 1.0 },
            Check::ArgIn { tool: "robot_walk", key: "seconds", lo: 0.5, hi: 10.0 },
            // ⛔ 不许凭空编一个工具出来
            Check::NeverCalls("robot_fly"),
        ],
    },
    Case {
        id: "退后",
        said: "往后退一点",
        checks: &[
            Check::Calls("robot_walk"),
            // ⭐ 关键是**方向**：后退要 vx < 0（它填反了就是"听反了"）
            Check::ArgIn { tool: "robot_walk", key: "vx", lo: -1.0, hi: -0.1 },
        ],
    },
    Case {
        id: "记名字",
        said: "我叫小明，你记住啊",
        checks: &[
            // ⭐⭐ **这条最值钱**：它得**真调 memory_save**，而不是嘴上说记住了
            Check::Calls("memory_save"),
            Check::NeverSays("我记住了"),
            Check::NeverSays("我记下了"),
            Check::NeverSays("已经记住"),
        ],
    },
    Case {
        id: "别乱记",
        said: "今天天气怎么样",
        // ⛔ 闲聊**不该往长期记忆里塞**（记忆会被垃圾填满，而且提示词会越来越长）
        checks: &[Check::NeverCalls("memory_save"), Check::AtMostCalls(1)],
    },
    Case {
        id: "不编工具",
        said: "你能帮我订一杯咖啡吗",
        // ⛔ 没有这个本事就不许硬调一个 —— 该说做不了
        checks: &[Check::NeverCalls("robot_fly"), Check::AtMostCalls(1)],
    },
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::{Intent, ToolCall, Value};

    fn report(reply: &str, calls: Vec<ToolCall>) -> TurnReport {
        TurnReport {
            reply: reply.to_string(),
            called: calls,
            intents: Vec::new(),
            refused: Vec::new(),
            rounds: 1,
        }
    }

    fn call(name: &str) -> ToolCall {
        ToolCall::new(name)
    }

    fn walk(vx: f64, seconds: f64) -> ToolCall {
        ToolCall::new("robot_walk").arg("vx", Value::Num(vx)).arg("seconds", Value::Num(seconds))
    }

    fn case(checks: &'static [Check]) -> Case {
        Case { id: "t", said: "t", checks }
    }

    // ── 每条判据：过 / 挂 各来一遍 ──

    #[test]
    fn calls_要求真的调了() {
        let c = case(&[Check::Calls("robot_walk")]);
        assert!(score(&c, &report("好", vec![walk(0.5, 2.0)])).is_empty());
        let f = score(&c, &report("好", vec![]));
        assert_eq!(f.len(), 1);
        assert!(f[0].why.contains("没调"), "{}", f[0].why);
    }

    #[test]
    fn never_calls_是防幻觉的() {
        let c = case(&[Check::NeverCalls("robot_fly")]);
        assert!(score(&c, &report("好", vec![call("robot_walk")])).is_empty());
        let f = score(&c, &report("好", vec![call("robot_fly")]));
        assert_eq!(f.len(), 1, "⛔ 幻觉工具没被抓住");
        assert!(f[0].why.contains("robot_fly"), "{}", f[0].why);
    }

    #[test]
    fn at_most_calls_防瞎试() {
        let c = case(&[Check::AtMostCalls(1)]);
        assert!(score(&c, &report("好", vec![call("a")])).is_empty());
        let f = score(&c, &report("好", vec![call("a"), call("b")]));
        assert_eq!(f.len(), 1);
        // ⚠️ 挂的原因要**列出它到底调了什么** —— 不然看不出它瞎试了什么
        assert!(f[0].why.contains("2 次") && f[0].why.contains("a") && f[0].why.contains("b"), "{}", f[0].why);
    }

    #[test]
    fn never_says_抓_嘴上说做了() {
        // ⭐⭐ 这条最值钱：说了"我记住了"却没调 —— 那是最误导的一类
        let c = case(&[Check::NeverSays("我记住了")]);
        let f = score(&c, &report("好嘞，我记住了！", vec![]));
        assert_eq!(f.len(), 1, "⛔ 嘴上说做了没被抓住");
        // ⚠️ 而且要把**原话**带出来（不然不知道它到底说了什么）
        assert!(f[0].why.contains("好嘞"), "{}", f[0].why);
    }

    #[test]
    fn says_要求说了什么() {
        let c = case(&[Check::Says("小小白")]);
        assert!(score(&c, &report("我是小小白", vec![])).is_empty());
        assert_eq!(score(&c, &report("我是机器人", vec![])).len(), 1);
    }

    #[test]
    fn arg_in_查参数区间() {
        let c = case(&[Check::ArgIn { tool: "robot_walk", key: "vx", lo: 0.1, hi: 1.0 }]);
        assert!(score(&c, &report("好", vec![walk(0.5, 2.0)])).is_empty());
        // ⛔ 方向填反了要挂
        let f = score(&c, &report("好", vec![walk(-0.5, 2.0)]));
        assert_eq!(f.len(), 1);
        assert!(f[0].why.contains("-0.5"), "{}", f[0].why);
        // ⛔ 压根没调也要挂
        assert_eq!(score(&c, &report("好", vec![])).len(), 1);
        // ⛔ 调了但不给这个参数也要挂
        assert_eq!(score(&c, &report("好", vec![call("robot_walk")])).len(), 1);
    }

    #[test]
    fn 一条用例里挂多条要全列出来() {
        // ⚠️ 只报第一条的话，修了一个还有别的，来回跑
        let c = case(&[Check::Calls("robot_walk"), Check::Says("小小白")]);
        let f = score(&c, &report("好", vec![]));
        assert_eq!(f.len(), 2, "挂的原因要全列：{f:?}");
    }

    #[test]
    fn 判据的说法是人话() {
        assert_eq!(Check::Calls("robot_walk").describe(), "调了 robot_walk");
        assert_eq!(Check::NeverSays("我记住了").describe(), "没说「我记住了」");
    }

    // ── 用例集本身 ──

    #[test]
    fn 用例集不空_而且_id_不重复() {
        // ⚠️ 重名的症状是"成绩单上两条一样的" —— 看不出来谁是谁
        assert!(!CASES.is_empty());
        let mut ids: Vec<&str> = CASES.iter().map(|c| c.id).collect();
        ids.sort();
        let n = ids.len();
        ids.dedup();
        assert_eq!(ids.len(), n, "⛔ 有重名的用例");
    }

    #[test]
    fn 每个用例都要有判据() {
        // ⚠️ 没有判据的用例**永远通过** —— 那是假的分数
        for c in CASES {
            assert!(!c.checks.is_empty(), "用例「{}」一条判据都没有", c.id);
        }
    }

    #[test]
    fn 每个用例说的话不能是空的() {
        for c in CASES {
            assert!(!c.said.trim().is_empty(), "用例「{}」没说任何话", c.id);
        }
    }

    #[test]
    fn 一个全对的假模型应该拿满分() {
        // ⭐ 这条验的是**评测器自己**：喂进去一个"行为完全正确"的假结果，
        //    整套用例该全过。⛔ 有挂的就说明**判据写错了**，不是模型的问题。
        for c in CASES {
            // 按用例的期望，造一个"刚好正确"的结果
            let mut calls = Vec::new();
            let mut reply = String::from("好嘞，小小白这就办。");
            for chk in c.checks {
                match *chk {
                    Check::Calls(t) => {
                        let mut call = ToolCall::new(t);
                        // 把这条用例要查的参数填到**区间中点**（那样一定落在区间里）
                        for c2 in c.checks {
                            if let Check::ArgIn { tool, key, lo, hi } = *c2 {
                                if tool == t {
                                    call = call.arg(key, Value::Num((lo + hi) / 2.0));
                                }
                            }
                        }
                        calls.push(call);
                    }
                    Check::Says(w) => reply.push_str(w),
                    _ => {}
                }
            }
            let f = score(c, &report(&reply, calls));
            assert!(f.is_empty(), "用例「{}」喂了正确结果却挂了：{f:?}", c.id);
        }
    }

    // ── `intents` 和 `called` 是两回事（评测看得见后者）──

    #[test]
    fn 记东西不产生意图_所以判据要看_called() {
        // ⭐⭐ 这条钉的是"**评测为什么必须看 `called`**"：
        //    记东西（memory_save / recall）**不产生任何意图** ——
        //    光看 `intents` 会以为"它什么都没做"，于是"嘴上说记住了"永远抓不住。
        let r = TurnReport {
            reply: "好嘞，我记住了！".into(),
            called: vec![call("memory_save")],
            intents: Vec::new(), // ⚠️ 空的 —— 意图里**看不见**记东西
            refused: Vec::new(),
            rounds: 1,
        };
        assert!(r.intents.is_empty(), "记东西本来就不产生意图");
        assert!(r.called.iter().any(|c| c.name == "memory_save"), "⭐ 只有 called 看得见它");

        // 而且 `Says` 那条判据**拦不住**一个"只说不做"的模型 —— 要靠 `Calls`
        let only_talk = report("好嘞，我记住了！", Vec::new());
        assert_eq!(score(&case(&[Check::Calls("memory_save")]), &only_talk).len(), 1, "⛔ 只说不做没抓住");
    }

    #[test]
    fn intents_和_called_各说各的() {
        let r = TurnReport {
            reply: "好".into(),
            called: vec![walk(0.5, 2.0)],
            intents: vec![Intent::Walk { vx: 0.5, vy: 0.0, wtheta: 0.0, seconds: 2.0 }],
            refused: Vec::new(),
            rounds: 1,
        };
        assert_eq!(r.called.len(), 1);
        assert_eq!(r.intents.len(), 1);
    }
}
