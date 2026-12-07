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

use brain_core::eval::{score, Fail, CASES};
use brain_core::port::{Body, Llm, Notebook};

use crate::app::App;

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
