//! ⭐ **第 3 步的判据**：提示词组装（`docs/大脑-方案.md` 第 9 节）
//!
//! > 提示词里要带上**机器人状态**；而且 **提示词和工具表必须是同一份开关裁出来的**。
//!
//! ⚠️ 后半句是本文件的重点：提示词写着"你可以走路"、工具表里却没有走路工具，
//!    模型就会**开始编**（说"我走了"其实没走）—— 这是最误导的那一类。
//!
//! ⚠️ 全程**不联网、不用密钥**（假大脑 + 假躯体）。

use brain_core::port::{Body, Role, ToolSpec};
use brain_core::prompt::{system_prompt, Persona};
use brain_core::tools;
use brain_core::Brain;
use brain_device::{FakeBody, FakeLlm};

/// 按"开关 → 提示词 + 工具表"这套约定组装一个脑子。
///
/// ⭐ 这就是 `agentd` 将来要写的那几行 —— 判据现在就把它们钉住。
fn build(persona: &Persona) -> Brain<FakeLlm, FakeBody> {
    let body = FakeBody::new();
    let tools: Vec<ToolSpec> = tools::enabled(persona.can_move);
    let prompt = system_prompt(persona, &body.state(), &tools, &[]);
    Brain::new(FakeLlm::say("你好呀。"), body, prompt).with_tools(tools)
}

#[test]
fn 提示词真的送给了模型_而且带着机器人状态() {
    let persona = Persona::default();
    let mut brain = build(&persona);

    let expected = brain.messages()[0].text.clone();
    brain.turn("你好").unwrap();

    let seen = &brain.llm().seen[0];
    assert_eq!(seen[0].role, Role::System, "第一条应该是 system");
    assert_eq!(seen[0].text, expected, "模型看到的 system 和组装出来的不一样");

    // ⭐ 状态真的进去了（假躯体的固定值）
    assert!(seen[0].text.contains("stand"), "没有运动模式：{}", seen[0].text);
    assert!(seen[0].text.contains("7.40"), "没有电量：{}", seen[0].text);
}

#[test]
fn 提示词和工具表用的是同一份开关() {
    // ── 开着：两边都提到走路 ──
    let on = build(&Persona::default());
    let prompt_on = &on.messages()[0].text;
    assert!(prompt_on.contains("robot_walk"), "提示词里没列走路工具");
    assert!(on.tools().iter().any(|t| t.name == "robot_walk"), "工具表里没有走路工具");

    // ── 关掉：两边都不提 ──
    let persona = Persona { can_move: false, ..Persona::default() };
    let off = build(&persona);
    let prompt_off = &off.messages()[0].text;

    assert!(!prompt_off.contains("robot_walk"), "⛔ 关掉了提示词还写着能走路：{prompt_off}");
    assert!(
        !off.tools().iter().any(|t| t.name == "robot_walk"),
        "⛔ 关掉了工具表里还有走路工具"
    );
    // ⭐ 而且**明说做不到** —— 不说的话它会自己编一个答案
    assert!(prompt_off.contains("只能聊天"), "没明说做不到：{prompt_off}");
}

#[test]
fn 关掉身体控制之后_急停还在() {
    let persona = Persona { can_move: false, ..Persona::default() };
    let brain = build(&persona);

    assert!(
        brain.tools().iter().any(|t| t.name == "robot_estop"),
        "⛔ 急停被裁掉了 —— 那是安全出口，不许跟着开关走"
    );
}

#[test]
fn 真正下发的意图带着提示词里承诺的能力() {
    // 端到端再走一遍：说"往前走两步" → 真的有一个 Walk 意图到身体
    let persona = Persona::default();
    let body = FakeBody::new();
    let t = tools::enabled(true);
    let prompt = system_prompt(&persona, &body.state(), &t, &[]);

    let llm = FakeLlm::calls(
        "robot_walk",
        vec![("vx", brain_core::port::Value::Num(0.5)), ("seconds", brain_core::port::Value::Num(2.0))],
    );
    let mut brain = Brain::new(llm, body, prompt).with_tools(t);

    let report = brain.turn("往前走两步").unwrap();

    assert_eq!(report.intents.len(), 1);
    assert!(report.refused.is_empty(), "不该有被拒的：{:?}", report.refused);
    assert_eq!(brain.body().intents, report.intents, "身体那侧没收到");
}
