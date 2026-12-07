//! ⭐⭐ **跑一遍用例集，出一张成绩单** —— 这就是"平台出决策"那件事。
//!
//! # 它回答什么
//!
//! > **换一套模型配置，行为是变好了还是变坏了？**
//!
//! ⛔ **不是**"这个模型好不好" —— 那要模型裁判和人（见 `cmemory/01` 的「质量三层」）。
//!    这里只做**第一层：硬判据**（该做的做了没）。⭐ 而它是唯一**免费 · 可回归 · 能进 CI** 的一层。
//!
//! # ⚠️⚠️ 两条"评测器自己的纪律"
//!
//! 1. **每条用例一个干净的对话**（[`App::reset_conversation`]）——
//!    ⛔ 不这么做的话，第二条会看到第一条的上下文，**而那个差别会被算到模型头上**。
//!    ⭐ 那是评测器自己造成的污染，不是模型的毛病。
//! 2. **用临时笔记本**（见 `main.rs`）——
//!    ⛔ 别让评测往**用户的真笔记本**里塞垃圾（"记名字"那条用例每跑一次就写一条）。
//!
//! # ⚠️ 判据挂在谁头上
//!
//! 用例里的判据要挑**模型的错**。⚠️ 如果某个工具是因为**环境**（没配笔记本/没配耳朵）
//! 而失败的，那是环境的问题 —— 跑评测前先看一眼启动那几行有没有 ⚠️。
//!
//! 用法：
//!
//! ```sh
//! make eval                 # 打真模型（⚠️ 花钱）
//! make eval FAKE=1          # 打假大脑（脱机，只验评测器自己通不通）
//! make eval REPEAT=3        # 每条跑 3 遍（看**稳定性**）
//! ```

use brain_core::eval::{score, Case, Check, Fail};
use brain_core::port::{Body, Llm, Notebook};

use crate::app::App;

// ─────────────────────── ⭐ 用例集**住在这儿**（2026-12-07 从 `core` 搬来）───────────────────────
//
// ⚠️ 它原来是 `core::eval::CASES` —— 🧪 搬过来是**「方案 C」那一刀**的一部分
//    （起因：用户说 *"后续的硬件会有差异，比如小小白是有手的，我的落地应用不一定有手"*）。
//
// **为什么它不该住 `core`**：下面这几条用例里写着「往前走两步」该调 `robot_walk` ——
//    ⛔ 那是**"双足拟人"这个身体的话**（`walk` 是个**形态名词**）。
//    ⭐ 而 `core` 的规矩是「**换设备、换平台都不改**」。
//    ⇒ 一句话：**"这个产品该怎么表现"是【产品】的验收标准，⛔ 不是平台的规定**。
//
// ⭐ **平台那边留的是引擎**（`brain_core::eval` 的 `Case` / `Check` / `score`）——
//    它一个字都不认识"走"，只认识"该调的工具调了没、参数落在区间里没"。
//
// ⚠️ 于是**机械判据**能成立了：`tools/check-layers.sh` 的 D 条扫 `core/src`，
//    形态名词（`walk` / `hand` / `leg` …）一个都不许有 —— 🧪 就是它把这份用例集赶出来的。

/// ⭐ **小小白的验收用例集** —— ⚠️ **一个样例**，⛔ 不是平台的规定。
///
/// ⚠️ **这是"起步"，不是"够用"** —— 每加一条都要能说出**它挂的时候病根在哪**。
/// ⭐ 加用例的方向：**每踩一次坑就把它钉成一条用例**（同上游"判据做成机械检查"）。
///    🧪 已经钉进去一条：`识数`（打招呼时它自己挥手，见 `cmemory/11-当前焦点.md` 待办⓪）。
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

/// 跑一遍，返回退出码（有挂的就非 0 —— 那样 CI 里能当判据用）。
pub fn run<L, B, N>(app: &App<L, B, N>, repeat: usize, quiet: bool) -> i32
where
    L: Llm + Send + Sync + 'static,
    B: Body + Send + Sync + 'static,
    N: Notebook + Send + Sync + 'static,
{
    let repeat = repeat.max(1);
    let n_cases = CASES.len();

    println!("⭐ 评测：{n_cases} 条用例 × {repeat} 遍");
    println!("   ⚠️ 这里只测**行为对不对**（硬判据）—— 措辞好不好要模型裁判或人，不在这儿。\n");

    let mut passed = 0usize;
    let mut total = 0usize;

    for case in CASES {
        let mut ok = 0usize;
        let mut last: Option<(Vec<Fail>, String)> = None;

        for _ in 0..repeat {
            total += 1;
            // ⭐ 每条一个**干净的对话** —— 不然上下文会污染下一条
            app.reset_conversation();

            match app.say(case.said) {
                Ok(report) => {
                    let fails = score(case, &report);
                    if fails.is_empty() {
                        ok += 1;
                        passed += 1;
                    } else {
                        last = Some((fails, report.reply.clone()));
                    }
                }
                // ⚠️ 模型那边出错**也是一种挂**（而且要说清是"模型报错"，
                //    不是"行为不对" —— 两者的病根完全不同）
                Err(why) => last = Some((vec![Fail { check: "（模型调用失败）".into(), why: why.clone() }], why)),
            }
        }

        // ⭐ 一行一条 —— `repeat` 遍里挂过就把**最后一次挂的**摆出来
        if ok == repeat {
            println!("  ✅ {:<10} 「{}」", case.id, case.said);
        } else {
            println!("  {} {:<10} 「{}」 —— {}/{} 遍过", if ok == 0 { "⛔" } else { "🟡" }, case.id, case.said, ok, repeat);
            if let Some((fails, reply)) = &last {
                for f in fails {
                    println!("        ⛔ {} —— {}", f.check, f.why);
                }
                if !quiet && !reply.is_empty() {
                    println!("        它说的是：{}", one_line(reply));
                }
            }
        }
    }

    let pct = (passed * 100).checked_div(total).unwrap_or(0);
    println!("\n═══════════ 成绩 ═══════════");
    println!("  {passed} / {total} 遍通过（{pct}%）");
    println!("  ⚠️ 这只说了「行为对不对」—— ⛔ 别拿它当「这模型好不好」的全部结论。");

    if passed == total {
        0
    } else {
        // ⭐ 非 0 ⇒ 能当判据用（`make eval` 挂了就是挂了）
        2
    }
}

/// 只留一行（长回复在成绩单上太占地方）。
fn one_line(s: &str) -> String {
    let flat = s.replace('\n', " ");
    let t: String = flat.trim().chars().take(60).collect();
    if flat.trim().chars().count() > 60 {
        format!("{t}…")
    } else {
        t
    }
}

// ─────────────────── 判据：**这一份用例集本身是不是好的** ───────────────────
//
// ⚠️ 这些原来在 `core::eval` 里（和 `CASES` 同一处）—— 🧪 2026-12-07 跟着用例集搬来了：
//    它们说的是**这一份用例**，⛔ 不是"这台引擎"（引擎的判据在 `brain_core::eval` 那边）。

#[cfg(test)]
mod tests {
    use super::*;
    use brain_core::brain::TurnReport;
    use brain_core::port::{ToolCall, Value};

    fn report(reply: &str, calls: Vec<ToolCall>) -> TurnReport {
        TurnReport { reply: reply.to_string(), called: calls, intents: Vec::new(), refused: Vec::new(), rounds: 1 }
    }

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
        //    整套用例该全过。⛔ 有挂的就说明**判据写错了**（或者两条判据互相打架），
        //    不是模型的问题。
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
}
