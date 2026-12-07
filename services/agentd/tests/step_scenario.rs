//! ⭐⭐ **换一个身体**的判据 —— 「方案 C」的收益**兑现**在这儿。
//!
//! > 起因：用户 2026-12-06 —— *"后续的硬件会有差异，比如小小白是有手的，
//! > 我的落地应用不一定有手"*。
//!
//! ⚠️ 这条判据要是**过不了**，那就说明"平台"这个词是空话 ——
//!    换个身体还得回来改 `core`。
//!
//! # ⭐ 这次换的是谁
//!
//! [`microduck`]（`device/src/scenario.rs`）—— **没有手**那个身体：
//! 两条腿 + 颈/头/嘴（🧪 形态事实来自 `radxa_platform/cmemory/03-本板实例.md`
//! 的「左腿 5 / 颈头嘴 5 / 右腿 5」和参考实现 `~/microduck/README.md`）。
//!
//! # ⛔ 这一整份**不碰 `core`**
//!
//! ⭐ 判据不只是"测试过了"，还有一条**机械的**：本刀那个 commit 只动
//! `device/` + `services/` + 文档 —— `git show --stat` 里**没有 `core/`**。
//! ⚠️ 而且 `tools/check-layers.sh` 的 **D 条**（`core` 里不许有形态名词）一直绿着。

use brain_core::port::{Body, Intent, Value};
use brain_core::prompt::{briefing, Persona};
use brain_device::{microduck_persona, xiaoxiaobai_persona};
use brain_core::Brain;
use brain_device::{microduck, xiaoxiaobai, FakeBody, FakeLlm};

/// ⭐ **同一个 `Brain`、同一个安全门** —— 换的只是**目录**。
fn brain(llm: FakeLlm, catalog: brain_core::tools::Catalog) -> Brain<FakeLlm, FakeBody> {
    // ⚠️ 这一份文件验的是"**换场景**" ⇒ 人格也拿鸭子那份（⭐ 一个场景 = 一份人格 + 一份目录）
    let persona = microduck_persona();
    let body = FakeBody::new();
    let b = briefing(&persona, &body.state(), &catalog, persona.can_move, &[]);
    Brain::new(llm, body, b.system, b.tools)
}

// ─────────────────── ⭐⭐ 换一个身体：它只认新身体的动作 ───────────────────

#[test]
fn 没有手的身体_挥手是它不认识的动作() {
    // ⛔ 小小白那套名字，鸭子**一个都不认识**（⭐ 不是"认得但报错"）
    let mut b = brain(
        FakeLlm::calls("robot_gesture", vec![("name", Value::Str("wave".into()))]),
        microduck(),
    );
    let report = b.turn("挥挥手").unwrap();

    assert!(report.intents.is_empty(), "⛔ 没手的身体竟然挥手了");
    assert!(b.body().intents.is_empty(), "⛔ 更不许下发给小脑");
    assert!(
        report.refused.iter().any(|s| s.contains("没有这个工具")),
        "该明说它不认识：{:?}",
        report.refused
    );
}

#[test]
fn 同一个引擎_鸭子的动作照样能下发() {
    // ⭐ 换个名字（`duck_head`）、换个参数（`pose`）—— **走的还是同一条路**：
    //    安全门 → `Intent::Act{名字,参数}` → `Body::command`
    let mut b = brain(
        FakeLlm::calls("duck_head", vec![("pose", Value::Str("nod".into()))]),
        microduck(),
    );
    let report = b.turn("点个头").unwrap();

    assert_eq!(report.intents.len(), 1);
    assert_eq!(report.intents[0].act_name(), "duck_head");
    assert_eq!(report.intents[0].act_text("pose"), Some("nod"));
    assert_eq!(b.body().intents, report.intents, "⭐ 身体那侧真的收到了");
}

#[test]
fn 参数表不一样_也没有一处是_core_在管的() {
    // ⛔ 鸭子没有 `vy`（两条腿不侧着挪）⇒ 拿小小白那套参数喂它，**安全门要拒**。
    //    ⭐ 拒的理由来自**鸭子那张表**（`ToolSpec::check`），⛔ 不是 core 心里有一张名单。
    let mut b = brain(
        FakeLlm::calls("duck_walk", vec![("vy", Value::Num(0.3)), ("seconds", Value::Num(2.0))]),
        microduck(),
    );
    let report = b.turn("横着挪一点").unwrap();

    assert!(report.intents.is_empty());
    let why = report.refused.join("；");
    assert!(why.contains("vy"), "要说是哪个参数不对：{why}");
    assert!(why.contains("不认识"), "理由该是「这张表里没有它」：{why}");
}

#[test]
fn 提示词跟着身体换_而且一个字都不提旧的() {
    let persona = microduck_persona();
    let body = FakeBody::new();
    let b = briefing(&persona, &body.state(), &microduck(), persona.can_move, &[]);

    // ⭐ 场景给的身体说法进去了（而且它**明说没有手** —— 不说模型就会编）
    assert!(b.system.contains("没有手"), "身体说法没进提示词：{}", b.system);
    assert!(b.system.contains("小鸭子"), "{}", b.system);
    // ⭐ **名字/人格也归场景** —— 🧪 这一条是**真跑出来的 bug**：
    //    拿鸭子的目录去聊，它**自称「小小白」**（"你是谁"原来写死在 `core` 的
    //    `Persona::default()` 里）。⇒ 一个场景 = **一份人格 + 一份目录**。
    assert!(b.system.contains("「小鸭子」"), "名字没跟着换：{}", b.system);
    // ⛔ 旧身体那套名字和说法**一个字都不许剩**（⭐ 连"脸"也算）
    for old in ["robot_walk", "robot_gesture", "滑板鞋", "小手臂", "小小白"] {
        assert!(!b.system.contains(old), "⛔ 提示词里还有旧的：{old}\n{}", b.system);
    }
    // ⭐ 而新身体的工具列出来了（且**只有**新身体的）
    assert!(b.system.contains("duck_walk") && b.system.contains("duck_head"), "{}", b.system);
    assert!(b.tools.iter().all(|t| t.name.starts_with("duck_") || t.name.starts_with("robot_get")
        || t.name == "memory_save" || t.name == "recall"), "工具表串了：{:?}", b.tools.iter().map(|t| t.name).collect::<Vec<_>>());
}

#[test]
fn 平台那几件两份都有_因为与形态无关() {
    // ⭐ 读状态 / 记事 / 查资料 —— 换身体（有没有手、腿还是轮子）**一个字都不用改**
    for c in [xiaoxiaobai(), microduck()] {
        let b = briefing(&xiaoxiaobai_persona(), &FakeBody::new().state(), &c, true, &[]);
        for t in ["robot_get_status", "memory_save", "recall"] {
            assert!(b.tools.iter().any(|x| x.name == t), "平台工具 {t} 没了");
        }
    }
}

#[test]
fn 关掉身体控制_两份都只剩安全出口() {
    // ⛔ 急停**不跟着开关走**（它是安全出口）—— ⭐ 换个身体这条也不许变
    for (c, estop) in [(xiaoxiaobai(), "robot_estop"), (microduck(), "duck_estop")] {
        let b = briefing(&Persona { can_move: false, ..xiaoxiaobai_persona() }, &FakeBody::new().state(), &c, false, &[]);
        assert!(b.tools.iter().any(|t| t.estop), "⛔ 急停被裁掉了");
        assert!(b.tools.iter().all(|t| !t.moves_body()), "⛔ 关掉了还能动");
        assert!(b.system.contains("只能聊天"), "{}", b.system);
        // ⭐ 但**急停照样下得去**（连小脑拒绝都挡不住它）
        let mut br = Brain::new(FakeLlm::calls(estop, vec![]), FakeBody::refusing("电量太低"), b.system, b.tools);
        let report = br.turn("快停下！").unwrap();
        assert_eq!(report.intents, vec![Intent::Estop], "⛔ 安全出口不许有前置条件");
    }
}
