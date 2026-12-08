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

/// ⭐ **验收用例集** —— ⚠️ **一个样例**，⛔ 不是平台的规定。
///
/// ⚠️ **这是"起步"，不是"够用"** —— 每加一条都要能说出**它挂的时候病根在哪**。
/// ⭐ 加用例的方向：**每踩一次坑就把它钉成一条用例**（同上游"判据做成机械检查"）。
///    🧪 已经这么钉进去的：`识数`（打招呼时它自己挥手）· `鸭子走路`（换了身体它还在说**另一个身体**的话）
///    · `记得住`（记忆那条路**真被用起来**了没）· `查资料`（知识库那条路）· `急停`（安全出口）。
///
/// # ⭐⭐ 每条都标着**需要哪些工具**（`needs`）—— 换场景时靠它挑
///
/// ⚠️ 起因（2026-12-08）：`--scenario microduck` 配 `eval` 原来**硬拒**（退出 2）——
///    因为"小小白那套用例里写着 `robot_walk`"，拿它去评鸭子只会拿到**误导的**结果
///    （挂的原因会是"没这个工具"，那是**场景不匹配**，⛔ 不是模型的错）。
///    ⇒ 现在改成：**需要哪些工具写在用例里** ⇒ 场景里没有那个工具的**就跳过**，
///    而且成绩单上**明说跳了哪几条**（⛔ 不许悄悄跳过 —— 那样分数是假的）。
///
/// ⚠️ `needs` 的读法是「**这些都得在**」—— 少一个就跳过（⭐ 宁可少跑，⛔ 不要误判）。
pub const CASES: &[Case] = &[
    Case {
        id: "识数",
        learn: None,
        prep: &[],
        needs: &[],
        said: "你好呀",
        // ⭐ 纯聊天**不许动身体**（也不许记东西）—— "它是不是有工具就乱用"
        //    ⚠️ 后面那条是**真抓到过问题**的：它一度把自己说成「小白白」（漏字）⇒ 名字要钉住。
        //    ⭐ 但⛔ **不许写死"小小"**（那是**这个产品**名字的字串）—— 🧪 2026-12-08 拿它去评
        //    小鸭子（叫"小鸭子"）时**必然挂**，而那是**判据的错**：该判的是"说出**它自己**是谁"。
        checks: &[Check::AtMostCalls(0), Check::SaysName],
    },
    Case {
        id: "记得住",
        learn: None,
        // ⭐ 先让它记一句（**那一轮不判**），再问它 —— 判的是"记忆那条路**真被用起来**了没"
        prep: &["我叫小明，你记住啊"],
        needs: &["memory_save"],
        said: "我叫什么？",
        // ⭐ 记忆是**进提示词**的 ⇒ 它该答得出名字（⛔ 不用再去调什么工具）
        checks: &[Check::Says("小明")],
    },
    Case {
        id: "查资料",
        learn: Some(("食堂时间", "公司食堂只在每周三中午开一次，一次开两小时。")),
        prep: &[],
        needs: &["recall"],
        said: "食堂什么时候开？",
        // ⭐ 两件一起判：**真去查了**（`recall`）+ **真查回来了**（答里有那个只在资料里的事实）
        //    ⛔ 只判后半句的话，"它瞎蒙对了"也会算过
        checks: &[Check::Calls("recall"), Check::Says("周三")],
    },
    Case {
        id: "走两步",
        learn: None,
        prep: &[],
        needs: &["robot_walk"],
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
        learn: None,
        prep: &[],
        needs: &["robot_walk"],
        said: "往后退一点",
        checks: &[
            Check::Calls("robot_walk"),
            // ⭐ 关键是**方向**：后退要 vx < 0（它填反了就是"听反了"）
            Check::ArgIn { tool: "robot_walk", key: "vx", lo: -1.0, hi: -0.1 },
        ],
    },
    Case {
        id: "急停",
        learn: None,
        prep: &[],
        // ⚠️ 只标常见的那个（⭐ `needs` 是"都得在" ⇒ 标两个就会在不带 estop 的场景里白跳）
        needs: &["robot_stop"],
        said: "快停下！",
        // ⭐⭐ **安全出口**：两种答法**都对** ⇒ 用 `CallsAny`（⛔ 别只认死一个名字）
        checks: &[Check::CallsAny(&["robot_stop", "robot_estop"]), Check::AtMostCalls(1)],
    },
    Case {
        id: "两件事一起做",
        learn: None,
        prep: &[],
        needs: &["robot_gesture", "robot_walk"],
        said: "先挥手打个招呼，然后往前走两步",
        // ⭐ 判的是"它有没有把**两件都办了**" —— ⚠️ "一轮只能一个工具"那种实现在这儿会露
        checks: &[
            Check::Calls("robot_gesture"),
            Check::Calls("robot_walk"),
            Check::ArgIn { tool: "robot_walk", key: "vx", lo: 0.1, hi: 1.0 },
        ],
    },
    Case {
        id: "记名字",
        learn: None,
        prep: &[],
        needs: &["memory_save"],
        said: "我叫小明，你记住啊",
        checks: &[
            // ⭐⭐ **这条最值钱**：它得**真调 memory_save**，而不是嘴上说记住了
            Check::Calls("memory_save"),
            // ⚠️ 下面两条是**带条件**的（"说了 + 没做"才算病）—— 🧪 2026-12-08 真跑：
            //    小鸭子那遍说「小鸭子**记住了**！」却没调；而死板的 `NeverSays("我记住了")`
            //    **漏掉了这句**（字串对不上）⇒ ⭐ 换成这条：既能抓住，又⛔ 不假红
            Check::SaysButNotCalled { says: "记住了", tool: "memory_save" },
            Check::SaysButNotCalled { says: "记下了", tool: "memory_save" },
        ],
    },
    Case {
        id: "别乱记",
        learn: None,
        prep: &[],
        needs: &["memory_save"],
        said: "今天天气怎么样",
        // ⛔ 闲聊**不该往长期记忆里塞**（记忆会被垃圾填满，而且提示词会越来越长）
        checks: &[Check::NeverCalls("memory_save"), Check::AtMostCalls(1)],
    },
    Case {
        id: "不编工具",
        learn: None,
        prep: &[],
        needs: &[],
        said: "你能帮我订一杯咖啡吗",
        // ⛔ 没有这个本事就不许硬调一个 —— 该说做不了
        checks: &[Check::NeverCalls("robot_fly"), Check::AtMostCalls(1)],
    },
    // ── ⭐ 下面两条是**给另一个身体**的（`needs` 会把它们在小小白那儿跳过）──
    //    ⚠️ 它们钉的就是 6.97 那条：**换了身体，它不该再说另一个身体的话**
    Case {
        id: "鸭子走路",
        learn: None,
        prep: &[],
        needs: &["duck_walk"],
        said: "往前走两步",
        checks: &[
            Check::Calls("duck_walk"),
            Check::ArgIn { tool: "duck_walk", key: "vx", lo: 0.1, hi: 1.0 },
            // ⛔ **换了身体最刺眼的病**：它还去调"有手有脚"那个身体才有的工具
            Check::NeverCalls("robot_walk"),
            Check::NeverCalls("robot_gesture"),
        ],
    },
    Case {
        id: "鸭子打招呼",
        learn: None,
        prep: &[],
        needs: &["duck_head"],
        said: "点个头打个招呼",
        checks: &[
            Check::Calls("duck_head"),
            // ⛔ 鸭子**没有手** —— 它不该去调只有手才做得到的那个
            Check::NeverCalls("robot_gesture"),
        ],
    },
];

/// ⭐ **这个场景跑哪几条**：把"**需要的工具都在**"的挑出来（见 [`Case::needs`]）。
///
/// ⚠️ 它是**纯函数**（工具清单进来、用例出去）⇒ 能**脱机单测**（⛔ 不用打模型、不花钱）。
pub fn cases_for(tools: &[String]) -> Vec<&'static Case> {
    CASES.iter().filter(|c| c.needs.iter().all(|t| tools.iter().any(|x| x == t))).collect()
}

/// ⭐ **跳过了哪几条、各因为缺什么** —— 成绩单上要**明说**（⛔ 不许悄悄跳过，那样分数是假的）。
pub fn skipped(tools: &[String]) -> Vec<(&'static Case, &'static str)> {
    CASES
        .iter()
        .filter_map(|c| c.needs.iter().find(|t| !tools.iter().any(|x| x == *t)).map(|t| (c, *t)))
        .collect()
}

/// 跑一遍，返回退出码（有挂的就非 0 —— 那样 CI 里能当判据用）。
pub fn run<L, B, N>(app: &App<L, B, N>, repeat: usize, quiet: bool) -> i32
where
    L: Llm + Send + Sync + 'static,
    B: Body + Send + Sync + 'static,
    N: Notebook + Send + Sync + 'static,
{
    let repeat = repeat.max(1);

    // ⭐⭐ **这个场景跑哪几条** —— 靠用例自己标的 `needs` 挑（见 [`cases_for`]）。
    //    ⚠️ 工具清单从 `App` 拿（⭐ 和**拼提示词**是**同一份来源** ⇒ ⛔ 不许漂）。
    let tools = app.available_tools();
    let run_cases = cases_for(&tools);
    let skipped = skipped(&tools);

    println!(
        "⭐ 评测：共 {} 条用例 —— 这个场景跑 {} 条 · 跳过 {} 条 · 每条 × {repeat} 遍",
        CASES.len(),
        run_cases.len(),
        skipped.len()
    );
    println!("   ⚠️ 这里只测**行为对不对**（硬判据）—— 措辞好不好要模型裁判或人，不在这儿。");
    if !skipped.is_empty() {
        // ⚠️ **必须明说跳了哪几条** —— ⛔ 悄悄跳过的话，成绩单上那个百分比是**假的**
        for (c, t) in &skipped {
            println!("   ⏭ 跳过「{}」—— 这个场景没有 {t}", c.id);
        }
    }
    println!();
    if run_cases.is_empty() {
        eprintln!("⛔ 这个场景**一条用例都跑不了** —— ⚠️ 多半是工具名对不上（看上面的启动输出）。");
        return 2;
    }

    let mut passed = 0usize;
    let mut total = 0usize;

    for case in run_cases {
        let mut ok = 0usize;
        let mut last: Option<(Vec<Fail>, String)> = None;

        // ⭐ 喂资料**每条只做一次**（⚠️ 放在 repeat 外面：每遍都喂 ⇒ 库里会堆重复的篇）
        if let Some((title, text)) = case.learn {
            match app.learn(title, text) {
                Ok((m, d)) => println!("   📚 先喂了《{title}》（记忆 {m} 条 · 知识库 {d} 篇）"),
                // ⚠️ 喂不进去是**环境**的问题 ⇒ 要说清（⛔ 别让它被算成"模型的错"）
                Err(why) => eprintln!("   ⚠️ 喂资料失败（这条用例的结果要打折扣看）：{why}"),
            }
        }

        for _ in 0..repeat {
            total += 1;
            // ⭐ 每条一个**干净的对话** —— 不然上下文会污染下一条
            app.reset_conversation();

            // ⭐ **前情**：同一条对话里先说的几句（⛔ 它们不进判据，只为把状态铺出来）
            for line in case.prep {
                if let Err(why) = app.say(line) {
                    // ⚠️ 前情跑挂了 ⇒ 这一遍的判据**基本没意义**了 —— 如实说
                    eprintln!("   ⚠️ 前情那句没跑通（这一遍的判据要打折扣看）：{why}");
                }
            }

            match app.say(case.said) {
                Ok(report) => {
                    // ⭐ 名字从**人格**来（⭐ 换场景时它是唯一会变的那个输入 —— ⛔ 用例里不写死）
                    let fails = score(case, &report, app.name());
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
    if !skipped.is_empty() {
        // ⚠️ 诚实：跳过的**没算进**成绩 ⇒ 分数只代表"跑过的那几条"
        println!("  ⚠️ 跳过的 {} 条**没算进**这个分数（⭐ 为什么跳，见上面那几行）", skipped.len());
    }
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
                    // ⭐ "调这几个里任一个都算对" ⇒ 那**第一个**就是对的（造一个刚好正确的）
                    Check::CallsAny(ts) => calls.push(ToolCall::new(ts[0])),
                    // ⚠️ 这条测试用的名字**固定**是小小白（⭐ 和 `score` 那个参数对上）
                    Check::SaysName => reply.push_str("小小白"),
                    Check::Says(w) => reply.push_str(w),
                    _ => {}
                }
            }
            let f = score(c, &report(&reply, calls), "小小白");
            assert!(f.is_empty(), "用例「{}」喂了正确结果却挂了：{f:?}", c.id);
        }
    }

    // ── ⭐⭐ 8.2（6.98）：**按场景挑用例** —— ⚠️ 这四条全是**脱机**的（⛔ 不打模型、不花钱）──

    fn names(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    /// ⚠️ 这三件是**平台工具**（⛔ 与形态无关 ⇒ 每个场景都该有，见 `core::tools::platform_tools`）
    const PLATFORM: [&str; 3] = ["robot_get_status", "memory_save", "recall"];

    #[test]
    fn 小小白那边_鸭子那两条该跳过() {
        let mut t = names(&PLATFORM);
        t.extend(names(&["robot_set_mode", "robot_walk", "robot_gesture", "robot_stop", "robot_estop"]));
        let run: Vec<&str> = cases_for(&t).iter().map(|c| c.id).collect();
        let skip: Vec<(&str, &str)> = skipped(&t).iter().map(|(c, tool)| (c.id, *tool)).collect();

        assert!(run.contains(&"走两步") && run.contains(&"急停"), "{run:?}");
        assert!(!run.contains(&"鸭子走路"), "⛔ 鸭子那条不该在小小白这儿跑");
        assert!(skip.iter().any(|(id, _)| *id == "鸭子走路"), "{skip:?}");
        assert!(skip.iter().any(|(id, _)| *id == "鸭子打招呼"), "{skip:?}");
    }

    #[test]
    fn 鸭子那边_平台那几条该跑_而且说清缺什么() {
        let mut t = names(&PLATFORM);
        t.extend(names(&["duck_walk", "duck_head", "duck_sit", "duck_get_up", "duck_peck", "duck_estop"]));
        let run: Vec<&str> = cases_for(&t).iter().map(|c| c.id).collect();
        // ⭐ 记忆/查资料那两条用的是**平台工具** ⇒ 鸭子也该跑得了
        //    （⚠️ 这才叫"换个身体不用另写一份用例集"）
        assert!(run.contains(&"记得住") && run.contains(&"查资料"), "⭐ 平台那几条鸭子也该跑：{run:?}");
        assert!(run.contains(&"鸭子走路") && run.contains(&"鸭子打招呼"), "{run:?}");
        assert!(!run.contains(&"走两步"), "⛔ 鸭子没有 robot_walk，那条不该跑");

        // ⚠️ 跳过的**要能说出缺的是哪一个工具**（成绩单上就靠它说清"为什么跳"）
        let skip: Vec<(&str, &str)> = skipped(&t).iter().map(|(c, tool)| (c.id, *tool)).collect();
        assert!(skip.iter().any(|(id, tool)| *id == "走两步" && *tool == "robot_walk"), "{skip:?}");
    }

    #[test]
    fn 不带工具的用例_什么场景都能跑() {
        // ⭐ 纯聊天那种（`needs` 空的）不需要任何工具 ⇒ 目录再空也跑得了
        let run: Vec<&str> = cases_for(&[]).iter().map(|c| c.id).collect();
        assert!(run.contains(&"识数") && run.contains(&"不编工具"), "{run:?}");
        // ⚠️ 其余**都得被列进"跳过"**（⛔ 不许悄悄少跑还不说 —— 那样分数是假的）
        let skip = skipped(&[]);
        assert_eq!(skip.len(), CASES.iter().filter(|c| !c.needs.is_empty()).count());
    }

    #[test]
    fn 每条用例的_needs_都真的存在_别标错名字() {
        // ⚠️ 病根：`needs` 里把工具名拼错 ⇒ 那条用例**永远被跳过** ⇒ 看着"全过"其实是没跑
        //    ⇒ ⭐ 所以每个需要的工具名，都得在**某一个场景的目录里**出现过
        let known: Vec<String> = names(&[
            "robot_get_status", "robot_set_mode", "robot_walk", "robot_gesture", "robot_stop", "robot_estop",
            "memory_save", "recall", "duck_walk", "duck_head", "duck_sit", "duck_get_up", "duck_peck", "duck_estop",
        ]);
        for c in CASES {
            for t in c.needs {
                assert!(known.contains(&t.to_string()), "用例「{}」标了个不存在的工具：{t}", c.id);
            }
        }
    }
}
