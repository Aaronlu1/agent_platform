//! ⭐⭐ **第 0 步的判据**：「说话 → 工具 → 意图」整条链路跑得通。
//!
//! ⚠️ 这一份是**整份方案的地基**：它成立，后面每一步都在宿主机上可回归。
//! ⛔ **不联网、不用密钥、不上板**（假大脑 + 假躯体 + 假目录）。
//!
//! # 🔁 2026-12-07 跟着方案 C 改过（⚙️「硬件会有差异」那一刀）
//!
//! | 原来 | 现在 |
//! |---|---|
//! | `Intent::Walk{vx,vy,wtheta,seconds}` | ⭐ `Intent::Act{name:"robot_walk", args}` |
//! | `core` 里一张**写死的**工具表 | ⭐ **目录由场景给**（这里是 `xiaoxiaobai()`） |
//! | 提示词和工具表**两处各自算** | ⭐ `briefing()` **一次给两样**（⛔ 对不上那个坑没了） |
//!
//! ⇒ 所以断言也从"比整个 `Intent` 结构"变成
//!    ⭐ **问出名字和参数**（`act_name()` / `act_num()`）—— 那才是判据真正关心的。

use brain_core::brain::MAX_ROUNDS;
use brain_core::port::{Body, Intent, Value};
use brain_core::prompt::{briefing, Persona};
use brain_device::xiaoxiaobai_persona;
use brain_core::Brain;
use brain_device::xiaoxiaobai;
use brain_device::{FakeBody, FakeLlm};

/// ⭐ 组装一个脑子 —— ⚠️ **工具表从目录来**（⛔ 不是从 `core` 里那张写死的表）。
fn brain(llm: FakeLlm) -> Brain<FakeLlm, FakeBody> {
    let persona = xiaoxiaobai_persona();
    let body = FakeBody::new();
    let b = briefing(&persona, &body.state(), &xiaoxiaobai(), persona.can_move, &[]);
    Brain::new(llm, body, b.system, b.tools)
}

// ─────────────────────────── 正向 ───────────────────────────

#[test]
fn 说往前走两步_会产生一个_walk_动作() {
    let mut b = brain(FakeLlm::calls(
        "robot_walk",
        vec![
            ("vx", Value::Num(0.5)),
            ("vy", Value::Num(0.0)),
            ("vtheta", Value::Num(0.0)),
            ("seconds", Value::Num(2.0)),
        ],
    ));

    let report = b.turn("往前走两步").expect("大模型没出错，不该是 Err");

    assert_eq!(report.intents.len(), 1);
    let it = &report.intents[0];
    // ⭐ 现在是问名字和参数，⛔ 不是比整个结构 —— 更贴判据真正关心的东西
    assert_eq!(it.act_name(), "robot_walk");
    assert_eq!(it.act_num("vx"), Some(0.5));
    assert_eq!(it.act_num("seconds"), Some(2.0));
    assert!(report.refused.is_empty(), "不该有被拒的：{:?}", report.refused);
    assert_eq!(report.rounds, 2, "第一轮要工具、第二轮回话");

    // ⭐ 这一条才是"跑通"：**身体那一侧真的收到了**
    assert_eq!(b.body().intents, report.intents);
}

#[test]
fn 只说不停_一个工具都不调也不该出事() {
    let mut b = brain(FakeLlm::say("你好呀，我是小小白。"));
    let report = b.turn("你好").unwrap();

    assert_eq!(report.reply, "你好呀，我是小小白。");
    assert_eq!(report.rounds, 1);
    assert!(report.intents.is_empty());
    assert!(b.body().intents.is_empty(), "⛔ 纯聊天不该动身体");
}

#[test]
fn 只读工具不产生意图_而是回一段状态给模型() {
    let mut b = brain(FakeLlm::calls("robot_get_status", vec![]));
    let report = b.turn("你现在什么状态").unwrap();

    assert!(report.intents.is_empty(), "读状态不是一次动作");
    assert!(report.refused.is_empty());
    // ⭐ 但它是**调过的** —— `called` 看得见（`intents` 看不见）
    assert_eq!(report.called.len(), 1);
    assert_eq!(report.called[0].name, "robot_get_status");
}

#[test]
fn 一轮里可以同时做几件事() {
    let calls = vec![
        brain_core::port::ToolCall::new("robot_set_mode").arg("mode", "stand"),
        brain_core::port::ToolCall::new("robot_gesture").arg("name", "wave"),
    ];
    let mut b = brain(FakeLlm::multi(calls));
    let report = b.turn("站好然后挥挥手").unwrap();

    let names: Vec<&str> = report.intents.iter().map(Intent::act_name).collect();
    assert_eq!(names, vec!["robot_set_mode", "robot_gesture"]);
    assert_eq!(report.intents[0].act_text("mode"), Some("stand"));
    assert_eq!(report.intents[1].act_text("name"), Some("wave"));
}

// ─────────────────────────── 负向（⛔ 故意喂坏的）───────────────────────────

#[test]
fn 越界的速度被安全门拒掉_而不是静默钳位() {
    let mut b = brain(FakeLlm::calls(
        "robot_walk",
        vec![("vx", Value::Num(5.0)), ("seconds", Value::Num(2.0))],
    ));
    let report = b.turn("冲过去").unwrap(); // ⚠️ 不是 Err —— 被拒要变回话给模型

    assert!(report.intents.is_empty(), "⛔ 越界不许产生任何意图");
    assert!(b.body().intents.is_empty(), "⛔ 身体那侧更不许收到");
    let why = report.refused.join("；");
    assert!(why.contains("vx=5"), "要说清是哪个参数、什么值：{why}");
    assert!(why.contains("超出"), "要说清超出哪一段：{why}");
}

#[test]
fn 未知工具名被拒_不会变成一次_看起来做了() {
    let mut b = brain(FakeLlm::calls("robot_fly", vec![]));
    let report = b.turn("飞一个").unwrap();

    assert!(report.intents.is_empty());
    assert!(b.body().intents.is_empty());
    assert!(report.refused.iter().any(|s| s.contains("没有这个工具")), "{:?}", report.refused);
}

#[test]
fn 白名单外的模式名被拒() {
    let mut b = brain(FakeLlm::calls("robot_set_mode", vec![("mode", Value::Str("fly".into()))]));
    let report = b.turn("飞起来").unwrap();

    assert!(report.intents.is_empty());
    let why = report.refused.join("；");
    assert!(why.contains("fly") && why.contains("只能是"), "{why}");
}

#[test]
fn 小脑拒绝时_整轮对话不该崩() {
    let persona = xiaoxiaobai_persona();
    let body = FakeBody::refusing("电量太低");
    let b = briefing(&persona, &body.state(), &xiaoxiaobai(), persona.can_move, &[]);
    let mut brain = Brain::new(FakeLlm::calls("robot_walk", vec![("seconds", Value::Num(2.0))]), body, b.system, b.tools);

    let report = brain.turn("往前走").unwrap(); // ⭐ 不是 Err

    assert!(report.intents.is_empty());
    assert_eq!(report.refused, vec!["robot_walk：电量太低".to_string()]);
}

#[test]
fn 急停连会拒绝的小脑都挡不住() {
    let persona = xiaoxiaobai_persona();
    let body = FakeBody::refusing("电量太低");
    let b = briefing(&persona, &body.state(), &xiaoxiaobai(), persona.can_move, &[]);
    let mut brain = Brain::new(FakeLlm::calls("robot_estop", vec![]), body, b.system, b.tools);

    let report = brain.turn("快停下！").unwrap();

    assert_eq!(report.intents, vec![Intent::Estop], "⛔ 安全出口不许有前置条件");
}

#[test]
fn 模型一直要工具会被轮次上限拦住() {
    let mut b = brain(FakeLlm::stuck("robot_stop", 8));
    let report = b.turn("转圈").unwrap();

    assert_eq!(report.rounds, MAX_ROUNDS, "⛔ 没有上限就是死循环");
    assert!(report.refused.iter().any(|s| s.contains("还在要工具")), "{:?}", report.refused);
}

// ─────────────────── ⭐⭐ 端到端：提示词里承诺的能力真的下发得下去 ───────────────────

#[test]
fn 提示词里承诺的能力_真的能下发() {
    let persona = xiaoxiaobai_persona();
    let body = FakeBody::new();
    // ⭐ 提示词和工具表**一起拿** —— 用的就是同一份开关，⛔ 结构上对不上是不可能的
    let b = briefing(&persona, &body.state(), &xiaoxiaobai(), persona.can_move, &[]);
    assert!(b.system.contains("robot_walk"), "提示词该列出来");
    assert!(b.tools.iter().any(|t| t.name == "robot_walk"), "工具表里该有");

    let llm = FakeLlm::calls("robot_walk", vec![("vx", Value::Num(0.5)), ("seconds", Value::Num(2.0))]);
    let mut brain = Brain::new(llm, body, b.system, b.tools);
    let report = brain.turn("往前走两步").unwrap();

    assert_eq!(report.intents.len(), 1);
    assert_eq!(report.intents[0].act_name(), "robot_walk");
}

// ─────────────────── ⭐⭐ 这一刀的核心：换目录 = 换一个身体 ───────────────────

#[test]
fn 关掉身体控制之后_急停还在_别的都没了() {
    let persona = Persona { can_move: false, ..xiaoxiaobai_persona() };
    let body = FakeBody::new();
    let b = briefing(&persona, &body.state(), &xiaoxiaobai(), persona.can_move, &[]);

    assert!(b.tools.iter().any(|t| t.estop), "⛔ 急停被裁掉了 —— 它是安全出口");
    assert!(!b.tools.iter().any(|t| t.moves_body()), "⛔ 关掉了还能动");
    // ⭐ 而提示词里也**一个字都不提身体**
    assert!(b.system.contains("只能聊天"), "应该明说做不到：{}", b.system);
    assert!(!b.system.contains("robot_walk"), "⛔ 关掉了还提动作名");
}

#[test]
fn 换一份目录就是换一个身体_core_一个字不改() {
    // ⭐⭐ 这条钉的就是**方案 C 的意义**：
    //    ——⭐ 同一个 `Brain`、同一个安全门，**换一份目录** ⇒ 它就只认新身体的动作。
    let persona = xiaoxiaobai_persona();
    let body = FakeBody::new();

    // 造一个"**没有手**、只会前进和停"的身体（⛔ 不碰 core）
    let mut legs_only = xiaoxiaobai();
    legs_only.tools.retain(|t| t.name != "robot_gesture" && t.name != "robot_set_mode");
    legs_only.body_hint = "我是一台轮式小车，只会前进和停，没有手。".to_string();

    let b = briefing(&persona, &body.state(), &legs_only, true, &[]);
    assert!(!b.tools.iter().any(|t| t.name == "robot_gesture"), "没手就不该有这个工具");
    assert!(!b.system.contains("robot_gesture"), "⛔ 提示词里也不该提");
    assert!(b.system.contains("轮式小车"), "身体的说法该跟着换：{}", b.system);

    // ⭐ 而"挥手"这个动作**现在是不认识的**（⛔ 不是"认得但报错"）
    let mut brain = Brain::new(FakeLlm::calls("robot_gesture", vec![("name", Value::Str("wave".into()))]), body, b.system, b.tools);
    let report = brain.turn("挥挥手").unwrap();
    assert!(report.intents.is_empty(), "⛔ 没手的身体竟然挥手了");
    assert!(report.refused.iter().any(|s| s.contains("没有这个工具")), "{:?}", report.refused);
}
