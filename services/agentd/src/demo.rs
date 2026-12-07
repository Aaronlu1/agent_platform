//! 脱机演示 —— 一屏看完「说话 → 工具 → 意图」，**含正负两个方向**。
//!
//! ⚠️ 走的是**假大脑按脚本回答**，⛔ 不联网、不用密钥、不花钱。
//!    所以它在 `make check` 的路子上跑得起来（那条路必须不联网）。
//!
//! ⭐ 它同时是**给人看的一页说明书**：提示词长什么样 · 越界怎么被拒 ·
//!    编造的工具名怎么被拒 —— 这些东西平时是看不见的。

use brain_core::port::{Body, Value};
use brain_core::prompt::{briefing, Persona};
use brain_core::Brain;
use brain_device::{FakeBody, FakeLlm};

use crate::app::intent_text;

/// 组装一个脑子。⭐ 真实现只改这一行的第一个参数。
///
/// ⚠️ 演示**不接笔记本**（`&[]` / `NoNotebook`）—— 于是记东西那两条工具
///    会**明确回"没配笔记本"**，而不是假装记下了。
fn new_brain(llm: FakeLlm, persona: &Persona) -> Brain<FakeLlm, FakeBody> {
    let body = FakeBody::new();
    // ⭐ 用「小小白」那份目录（⚠️ 一个**样例**，不是平台规定）
    let catalog = brain_device::xiaoxiaobai();
    let b = briefing(persona, &body.state(), &catalog, persona.can_move, &[]);
    Brain::new(llm, body, b.system, b.tools)
}

pub fn run() {
    println!("agentd —— 大脑（脱机演示）");
    println!("⚠️ 下面每一轮都走【假大脑】按脚本回答，⛔ 不联网、不用密钥。");
    println!("⚠️ 假大脑不看你说了什么 —— 一个场景一个脑子，别把它当「会应答」的。\n");

    show_prompt("默认（能动身体）", &brain_device::xiaoxiaobai_persona());
    show_prompt("关掉「允许动身体」之后", &Persona { can_move: false, ..brain_device::xiaoxiaobai_persona() });

    let p = brain_device::xiaoxiaobai_persona();

    scenario("聊两句（不动身体）", "你好呀", &p, FakeLlm::say("你好呀，我是小小白。"));
    scenario(
        "往前走两步",
        "往前走两步",
        &p,
        FakeLlm::calls(
            "robot_walk",
            vec![("vx", Value::Num(0.5)), ("vy", Value::Num(0.0)), ("vtheta", Value::Num(0.0)), ("seconds", Value::Num(2.0))],
        ),
    );
    scenario(
        "站好挥挥手（一轮里两件事）",
        "站好然后挥挥手",
        &p,
        FakeLlm::multi(vec![
            brain_core::port::ToolCall::new("robot_set_mode").arg("mode", "stand"),
            brain_core::port::ToolCall::new("robot_gesture").arg("name", "wave"),
        ]),
    );

    // ── ⛔ 负向：故意喂坏的，看它是不是真被挡住 ──
    let p = brain_device::xiaoxiaobai_persona();
    scenario(
        "⛔ 负向：速度越界（vx=5）",
        "冲过去",
        &p,
        FakeLlm::calls_then(
            "robot_walk",
            vec![("vx", Value::Num(5.0)), ("seconds", Value::Num(2.0))],
            "哎呀，这个速度我做不了。",
        ),
    );
    scenario("⛔ 负向：模型编了个不存在的工具", "飞一个", &p, FakeLlm::calls_then("robot_fly", vec![], "我好像没有这个本事。"));
    scenario(
        "⛔ 负向：参数名写错了",
        "往前走",
        &p,
        FakeLlm::calls_then(
            "robot_walk",
            vec![("速度", Value::Num(1.0)), ("seconds", Value::Num(2.0))],
            "我重新说一遍，往前走两秒。",
        ),
    );
}

/// 把送进模型的 system 提示词打出来 —— ⭐ 这是"看不见的那一半"，值得看一眼。
fn show_prompt(title: &str, persona: &Persona) {
    println!("── 提示词：{title} ─────────────────────────");
    let body = FakeBody::new();
    let catalog = brain_device::xiaoxiaobai();
    println!("{}\n", briefing(persona, &body.state(), &catalog, persona.can_move, &[]).system);
}

fn scenario(title: &str, said: &str, persona: &Persona, llm: FakeLlm) {
    println!("── {title} ─────────────────────────");
    println!("你：{said}");

    let mut brain = new_brain(llm, persona);
    match brain.turn(said) {
        Ok(report) => {
            if !report.reply.is_empty() {
                println!("机器人：{}", report.reply);
            }
            for intent in &report.intents {
                println!("  ⭐ 下发给小脑：{}", intent_text(intent));
            }
            for no in &report.refused {
                println!("  ⛔ 被拒：{no}");
            }
            println!("  （用了 {} 轮）", report.rounds);
        }
        // ⚠️ Err 只可能是"大模型那边错了"（网络/鉴权/额度）。
        //    工具被拒、小脑拒绝**都不是** Err —— 它们要变成话回给模型。
        Err(why) => println!("  ⛔ 大模型出错：{why}"),
    }
    println!();
}
