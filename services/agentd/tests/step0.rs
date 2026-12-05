//! ⭐⭐ **第 0 步的判据**（`docs/大脑-方案.md` 第 9 节）
//!
//! > **不联网、不用密钥、不上板** —— 整条「说话 → 工具 → 意图」链路跑得通。
//!
//! ⚠️ 这一份是**整份方案的地基**：它成立，后面每一步都在宿主机上可回归；
//!    它不成立，"接口住在 core"就只是句口号。
//!
//! ⚠️ **负向也要验**（radxa_platform 那条：**"✅ 干净"在证明它之前什么都不算**）——
//!    所以下面一半的用例是**故意喂坏东西**，看它是不是真的被挡住。

use brain_core::brain::MAX_ROUNDS;
use brain_core::port::{Intent, Value};
use brain_core::Brain;
use brain_device::{FakeBody, FakeLlm};

fn brain(llm: FakeLlm) -> Brain<FakeLlm, FakeBody> {
    Brain::new(llm, FakeBody::new(), "你是小小白，一个会走路的桌面机器人。")
}

// ─────────────────────────── 正向 ───────────────────────────

#[test]
fn 说往前走两步_会产生一个_walk_意图() {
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

    assert_eq!(
        report.intents,
        vec![Intent::Walk { vx: 0.5, vy: 0.0, wtheta: 0.0, seconds: 2.0 }]
    );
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
}

#[test]
fn 一轮里可以同时做几件事() {
    let calls = vec![
        brain_core::port::ToolCall::new("robot_set_mode").arg("mode", "stand"),
        brain_core::port::ToolCall::new("robot_gesture").arg("name", "wave"),
    ];
    let mut b = brain(FakeLlm::multi(calls));

    let report = b.turn("站好然后挥挥手").unwrap();

    assert_eq!(
        report.intents,
        vec![
            Intent::SetMode { name: "stand".to_string() },
            Intent::Gesture { name: "wave".to_string() },
        ]
    );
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
    // ⚠️ 断言**关键信息**（哪个参数、什么值、超出了哪一段），⛔ 不钉整句文案 ——
    //    文案会因为参数表重构而变，钉死了就会到处假红。
    let why = report.refused.join("；");
    assert!(why.contains("vx=5"), "要说清是哪个参数、什么值：{why}");
    assert!(why.contains("超出") && why.contains("-1..1"), "要说清超出哪一段：{why}");
}

#[test]
fn 未知工具名被拒_不会变成一次_看起来做了() {
    let mut b = brain(FakeLlm::calls("robot_fly", vec![]));

    let report = b.turn("飞一个").unwrap();

    assert!(report.intents.is_empty());
    assert!(b.body().intents.is_empty());
    assert!(
        report.refused.iter().any(|s| s.contains("没有这个工具")),
        "幻觉出来的工具名要被挡住：{:?}",
        report.refused
    );
}

#[test]
fn 白名单外的模式名被拒() {
    let mut b = brain(FakeLlm::calls("robot_set_mode", vec![("mode", Value::Str("fly".into()))]));

    let report = b.turn("飞起来").unwrap();

    assert!(report.intents.is_empty());
    let why = report.refused.join("；");
    assert!(why.contains("fly"), "要说清是哪个值不行：{why}");
    assert!(why.contains("只能是"), "要列出允许哪些：{why}");
}

#[test]
fn 小脑拒绝时_整轮对话不该崩() {
    let mut b = Brain::new(
        FakeLlm::calls("robot_walk", vec![("seconds", Value::Num(2.0))]),
        FakeBody::refusing("电量太低"),
        "s",
    );

    let report = b.turn("往前走").unwrap(); // ⭐ 不是 Err

    assert!(report.intents.is_empty());
    assert_eq!(report.refused, vec!["robot_walk：电量太低".to_string()]);
}

#[test]
fn 急停连会拒绝的小脑都挡不住() {
    let mut b = Brain::new(
        FakeLlm::calls("robot_estop", vec![]),
        FakeBody::refusing("电量太低"),
        "s",
    );

    let report = b.turn("快停下！").unwrap();

    assert_eq!(report.intents, vec![Intent::Estop], "⛔ 安全出口不许有前置条件");
}

#[test]
fn 模型一直要工具会被轮次上限拦住() {
    let mut b = brain(FakeLlm::stuck("robot_stop", 8));

    let report = b.turn("转圈").unwrap();

    assert_eq!(report.rounds, MAX_ROUNDS, "⛔ 没有上限就是死循环");
    assert!(report.refused.iter().any(|s| s.contains("还在要工具")), "{:?}", report.refused);
}
