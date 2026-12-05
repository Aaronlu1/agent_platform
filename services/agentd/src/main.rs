//! # agentd —— 把 `core` + `device` 组装成一个能跑的东西
//!
//! ⚠️ **本期它还只是个"脱机演示"** —— 真 LLM 客户端（`device::llm_http`）还没写。
//!    所以现在跑起来看到的是**假大脑**在按脚本回答。
//!    ⭐ 这不是占位符摆样子：它证明的是**组装这一步是通的** ——
//!    `Brain<真实现, 真实现>` 和 `Brain<假, 假>` 是**同一个 Brain**。
//!
//! ⚠️ **假大脑是"脚本"，不是"会应答"** —— 它不看你说了什么，只按写好的顺序吐。
//!    所以下面**一个场景配一个全新的脑子** —— 不然脚本会和对话错位，读起来像 bug。
//!
//! 跑法：`make run`（或 `cargo run -p agentd`）

use brain_core::port::{Body, Intent, ToolSpec, Value};
use brain_core::prompt::{system_prompt, Persona};
use brain_core::{tools, Brain};
use brain_device::{FakeBody, FakeLlm};

/// ⭐ **组装一个脑子** —— 这几行就是"真实现"将来唯一要改的地方：
/// `Brain::new(LlmHttp::new(...), BodyCmd::new(...), prompt)`
/// ⛔ 下面那些调用一个字都不用动 —— 这就是"接口住在 core"换来的东西。
///
/// ⚠️ **两处必须用同一份 `tools`**：提示词里写了"你可以走路"、
///    工具表里却没有 = 模型会开始编。判据在 `tests/step3.rs` 里钉着。
fn new_brain(llm: FakeLlm, persona: &Persona) -> Brain<FakeLlm, FakeBody> {
    let body = FakeBody::new();
    let tools: Vec<ToolSpec> = tools::enabled(persona.can_move);
    let prompt = system_prompt(persona, &body.state(), &tools);
    Brain::new(llm, body, prompt).with_tools(tools)
}

fn main() {
    println!("agentd —— 大脑（脱机演示）");
    println!("⚠️ 真 LLM 客户端还没接上，下面每一轮都走【假大脑】按脚本回答。");
    println!("⚠️ 假大脑不看你说了什么 —— 一个场景一个脑子，别把它当「会应答」的。\n");

    // ── 先看看"送进模型的那段提示词"长什么样 ──
    show_prompt("默认（能动身体）", &Persona::default());
    show_prompt(
        "关掉「允许动身体」之后",
        &Persona { can_move: false, ..Persona::default() },
    );

    // ── 正向：真的会产生意图 ──
    scenario("聊两句（不动身体）", "你好呀", &Persona::default(), FakeLlm::say("你好呀，我是小小白。"));

    scenario(
        "往前走两步",
        "往前走两步",
        &Persona::default(),
        FakeLlm::calls(
            "robot_walk",
            vec![
                ("vx", Value::Num(0.5)),
                ("vy", Value::Num(0.0)),
                ("vtheta", Value::Num(0.0)),
                ("seconds", Value::Num(2.0)),
            ],
        ),
    );

    scenario(
        "站好挥挥手（一轮里两件事）",
        "站好然后挥挥手",
        &Persona::default(),
        FakeLlm::multi(vec![
            brain_core::port::ToolCall::new("robot_set_mode").arg("mode", "stand"),
            brain_core::port::ToolCall::new("robot_gesture").arg("name", "wave"),
        ]),
    );

    // ── ⛔ 负向：故意喂坏的，看它是不是真被挡住 ──
    scenario(
        "⛔ 负向：速度越界（vx=5）",
        "冲过去",
        &Persona::default(),
        FakeLlm::calls_then(
            "robot_walk",
            vec![("vx", Value::Num(5.0)), ("seconds", Value::Num(2.0))],
            "哎呀，这个速度我做不了。",
        ),
    );

    scenario(
        "⛔ 负向：模型编了个不存在的工具",
        "飞一个",
        &Persona::default(),
        FakeLlm::calls_then("robot_fly", vec![], "我好像没有这个本事。"),
    );

    scenario(
        "⛔ 负向：参数名写错了",
        "往前走",
        &Persona::default(),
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
    let tools = tools::enabled(persona.can_move);
    println!("{}\n", system_prompt(persona, &body.state(), &tools));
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
                println!("  ⭐ 下发给小脑：{}", describe(intent));
            }
            for no in &report.refused {
                println!("  ⛔ 被拒：{no}");
            }
            println!("  （用了 {} 轮）", report.rounds);
        }
        // ⚠️ Err 只可能是"大模型那边错了"（网络/鉴权/限流）。
        //    工具被拒、小脑拒绝**都不是** Err —— 它们要变成话回给模型。
        Err(why) => println!("  ⛔ 大模型出错：{why}"),
    }
    println!();
}

/// 把人话还回去 —— ⛔ 意图是给机器的，打印时要说人话。
fn describe(intent: &Intent) -> String {
    match intent {
        Intent::SetMode { name } => format!("切模式 → {name}"),
        Intent::Walk { vx, vy, wtheta, seconds } => {
            format!("走 {seconds} 秒（vx={vx} vy={vy} wtheta={wtheta}）")
        }
        Intent::Gesture { name } => format!("做个动作 → {name}"),
        Intent::Stop => "停下".to_string(),
        Intent::Estop => "⛔ 急停".to_string(),
    }
}
