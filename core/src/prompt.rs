//! 提示词组装 —— ⭐ **纯逻辑**，住 `core`。
//!
//! ## 为什么它住 core
//!
//! 它是**"想"这一半的一部分**：往里塞的是**状态**（人格 · 运动模式 · 电量 · 工具表），
//! ⛔ 不是平台事实。⭐ 所以它在这儿能被 `cargo test` 逐条断言，**不用联网、不用上板**。
//!
//! ## ⛔ 一条边界
//!
//! 这里**只组装文本**。
//! - 工具**怎么发**（JSON Schema）是 [`crate::port::ToolSpec`] 的事
//! - 工具**怎么校验**是 [`crate::tools`] 的事
//! - ⛔ 这里**不做**任何"这段提示词会让模型变好"的调参 —— 那是拿真模型试出来的事
//!
//! ## ⚠️ 两个开关是**两件事**（别混）
//!
//! | 开关 | 谁决定 | 效果 |
//! |---|---|---|
//! | [`Persona::can_move`] | **用户**（"让它能动"） | 关掉时提示词里**一个字都不提身体** |
//! | `tools` 空不空 | **模型支不支持工具调用** | 空的时候也**不提**（提了它也没法调） |

use crate::port::{BodyState, Note, NoteSource, ToolSpec};

use crate::tools::Catalog;

/// 人格设定 —— ⭐ 这里是**唯一**该出现"性格"的地方。
///
/// ⚠️⚠️ **但"具体是谁、什么性格"⛔ 不是平台的规定** —— 🧪 2026-12-07 起
///    这个类型**没有 `Default`**（原来那一份写死的是「小小白」，
///    结果拿 microduck 的目录去聊，它**自称「小小白」**——
///    那是【小小白这个产品】的脸，被**平台层**预置了）。
///
/// ⭐ **人格由【场景/产品】给**（样例在 `device/src/scenario.rs`：
///    `xiaoxiaobai_persona()` / `microduck_persona()`）—— 同一个道理：
///    **"你是谁"跟"你长什么样"一样，都是场景的**，⛔ 平台一个字都不该定。
///
/// ⚠️ 两个字段**分工别混**：
/// - 这里只写**性格 / 说话方式**（"好奇、爱聊天、说话简短"）
/// - ⛔ **能力别写在这儿** —— "能不能走、有没有手"归 [`crate::tools::Catalog::body_hint`]
///   （写了又做不到 = 模型会开始编）
#[derive(Debug, Clone, PartialEq)]
pub struct Persona {
    pub name: String,
    /// 人格描述。⚠️ 是**给模型看的散文**，⛔ 不是给代码解析的。
    pub text: String,
    /// 允许动身体吗。⛔ 关掉时提示词里**不许**出现任何"你可以走路"这类话
    /// （说了又做不到 = 模型会开始编）。
    pub can_move: bool,
}

/// ⭐ 一轮要用的东西：**提示词 + 工具表**。
///
/// ⚠️⚠️ **两个一起给** —— 因为"提示词里写着能走路、工具表里却没有走路工具"
///    会让模型**开始编**（说"我走了"其实没走）。
///    🧪 原来这是**两处各自算**的（一个 `system_prompt` + 一个 `tools::enabled`），
///    靠一条判据钉着"两边要用同一个开关"。
///    ⇒ ⭐ 现在**一起生成** ⇒ 那个坑**从构造上就没了**。
#[derive(Debug, Clone, PartialEq)]
pub struct Briefing {
    pub system: String,
    pub tools: Vec<ToolSpec>,
}

/// 组装这一轮的提示词 + 工具表。
///
/// ⚠️ **每轮都重新组装** —— 因为机器人状态（模式 / 电量）和记忆都会变。
///
/// ⚠️ **身体的说法从 [`Catalog::body_hint`] 来** —— ⛔ 不是写死在这儿的。
///    🧪 原来这儿写着「**行走前机器人必须先站立**」—— 那对**轮式或固定桌面**的
///    机器人**根本不成立**。⇒ 现在那句话由**场景**给。
pub fn briefing(
    persona: &Persona,
    state: &BodyState,
    catalog: &Catalog,
    can_move: bool,
    memories: &[Note],
) -> Briefing {
    // ⭐ 工具表**在这儿裁** —— 提示词和它用的是同一份，⛔ 不可能对不上
    let tools = catalog.enabled(can_move);

    let mut lines: Vec<String> = Vec::new();

    let text = persona.text.trim();
    if !text.is_empty() {
        lines.push(text.to_string());
    }
    // ⚠️ 名字要**钉住**（🧪 2026-12-07 真模型实测）：只写「你的名字是 X」时，
    //    它打招呼会把自己说成**另一个人**（实测：小小白 → 说成「小白白」）。
    //    ⇒ ⭐ 对一个机器人来说**名字是身份**，说错是行为问题，⛔ 不是措辞问题。
    lines.push(format!(
        "你的名字是「{}」—— ⛔ 就是这几个字，别写错、别漏字，介绍自己时照原样说。",
        persona.name.trim()
    ));

    // ── 机器人现在什么样 ──
    // ⚠️ 说清是「**实际**在什么模式」，不是"我们想让它去什么模式" —— 差一个字就是两回事
    let mode = if state.mode.trim().is_empty() { "不知道".to_string() } else { state.mode.trim().to_string() };
    lines.push(format!("\n[机器人当前状态] 运动模式：{mode}；电池 {:.2} V", state.battery_v));

    // ── ⭐ 关于用户的记忆 ──
    // ⚠️ 空的时候**整段不出现** —— ⛔ 不写"你有 0 条记忆"（那只会占地方）
    let known: Vec<&str> = memories
        .iter()
        .filter(|m| m.source == NoteSource::Memory && !m.text.trim().is_empty())
        .map(|m| m.text.trim())
        .collect();
    if !known.is_empty() {
        lines.push("\n[关于用户的记忆]（你以前记下来的。⛔ 别整段复述，聊到相关的事时自然地用）".to_string());
        for k in known {
            lines.push(format!("- {k}"));
        }
    }

    // ── 能不能动身体 ──
    let body_on = can_move && tools.iter().any(ToolSpec::moves_body);
    if body_on {
        // ⭐ **这个身体是什么样，由场景说**（⚠️ 形态假设归 `body_hint`）
        //
        // ⚠️ 后面那两行是**加硬过的那条约束**（🧪 2026-12-07 真模型实测）：
        //    原来只写着「只有用户明确要求时才移动身体」——
        //    🧪 结果**打个招呼它自己就挥了手**（`make eval` 的 `识数` 那条 **0/3** 稳定挂）。
        //    ⭐ 病根两处：① "挥手"被它当成了**寒暄**（不算"移动身体"）
        //              ② 工具描述里写着「（打招呼、表达情绪等）」——**自己招的**
        //    ⇒ 所以这句**点名道姓**：寒暄/打招呼**也算做动作**，⛔ 不许自己来。
        lines.push(format!(
            "\n[身体控制] {}\
             **只有用户明确要求时才移动身体** \
             —— ⛔ **打招呼、寒暄、表达情绪时都不许自己发起动作**（挥手、比心这类也算），\
             想说好听的用嘴说就行；\
             ⭐ **要做的事必须真的调工具** —— ⛔ 只说「我这就走两步」而不调，等于没做；\
             动作做完再用一句话说明你做了什么。",
            catalog.body_hint.trim()
        ));
        let names: Vec<&str> = tools.iter().map(|t| t.name).collect();
        lines.push(format!("[可用工具] {}", names.join(" · ")));
    } else {
        // ⭐ 说清楚"你现在不能动" —— ⛔ 不装作能，也不装作没有身体
        lines.push("\n[身体控制] 现在没有可用的身体控制工具，只能聊天。不要说自己能走动或做动作。".to_string());
    }

    Briefing { system: lines.join("\n"), tools }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::{Param, ParamKind, ToolKind};

    /// ⚠️ **判据用的**目录 —— ⛔ 它**不在 `core` 的非测试代码里**（那正是这一刀的目的）。
    const P_MODE: Param = Param {
        name: "mode",
        desc: "哪个模式",
        kind: ParamKind::Pick(&["one", "two"]),
        required: true,
    };

    fn catalog(hint: &str) -> Catalog {
        Catalog {
            body_hint: hint.to_string(),
            tools: vec![
                ToolSpec { name: "go", desc: "动一动", params: &[], kind: ToolKind::Body, estop: false },
                ToolSpec { name: "shape", desc: "换形状", params: &[P_MODE], kind: ToolKind::Body, estop: false },
                ToolSpec { name: "panic", desc: "急停", params: &[], kind: ToolKind::Body, estop: true },
                ToolSpec { name: "peek", desc: "读状态", params: &[], kind: ToolKind::Status, estop: false },
            ],
        }
    }

    const HINT: &str = "我有一对能摆姿势的小手臂；我能在地面上移动。";

    /// ⚠️ **判据用的**人格 —— ⛔ `core` 里**不许**预置一份（那是场景/产品的事）。
    fn persona() -> Persona {
        Persona {
            name: "小小白".to_string(),
            text: "你是一个桌面上的小机器人，个子不高，性格好奇、爱聊天。说话简短、口语化。".to_string(),
            can_move: true,
        }
    }

    fn state() -> BodyState {
        BodyState { mode: "stand".to_string(), battery_v: 7.42 }
    }

    fn text(can_move: bool, memories: &[Note]) -> String {
        briefing(&persona(), &state(), &catalog(HINT), can_move, memories).system
    }

    #[test]
    fn 名字和人格都进去了() {
        let t = text(true, &[]);
        assert!(t.contains("小小白"), "没有名字：{t}");
        assert!(t.contains("爱聊天"), "没有人格：{t}");
    }

    #[test]
    fn 状态进去了_而且说的是实际模式() {
        let t = text(true, &[]);
        assert!(t.contains("stand") && t.contains("7.42"), "{t}");
    }

    #[test]
    fn 模式不知道时如实说不知道() {
        let s = BodyState { mode: String::new(), battery_v: 0.0 };
        let b = briefing(&persona(), &s, &catalog(HINT), true, &[]);
        assert!(b.system.contains("不知道"));
    }

    // ── ⭐⭐ 这一刀的核心：**身体的说法由场景给** ──

    #[test]
    fn 寒暄也不许自己动_这条约束在提示词里() {
        // 🧪 2026-12-07 真模型实测：只说了一句「你好呀」，它自己挥了手（`识数` 那条 0/3）。
        //    ⚠️ 病根是它把"打招呼挥个手"当成了寒暄 ⇒ 光写「只有用户明确要求时才移动身体」不够。
        let t = text(true, &[]);
        assert!(t.contains("打招呼"), "那条加硬的约束没进提示词：{t}");
        assert!(t.contains("不许自己发起动作"), "话要说死：{t}");
    }

    #[test]
    fn 说了要做就必须真调工具_这条约束在提示词里() {
        // 🧪 2026-12-08 加硬：`两件事一起做` 那条有 1/3 遍它只挥了手，
        //    然后**嘴上说**「现在切换到行走模式，准备往前走两步～」却没调 walk
        //    ⇒ ⭐ "嘴上说做了"这类病，判据抓得到（`NeverSays` 那族的近亲）
        let t = text(true, &[]);
        assert!(t.contains("必须真的调工具"), "话要说死：{t}");
        assert!(t.contains("而不调，等于没做"), "要说清后果：{t}");
    }

    #[test]
    fn 名字要钉住_不许写错() {
        // 🧪 同一次实测的另一半：把自己说成「小白白」（漏了一个字）。
        //    ⭐ 名字是身份 ⇒ 说错算行为问题，所以要**明说"别写错"**，⛔ 不能只写"你的名字是 X"。
        let t = text(true, &[]);
        assert!(t.contains("小小白"), "{t}");
        assert!(t.contains("别写错"), "没有钉住名字：{t}");
    }

    #[test]
    fn 身体的说法来自目录_不是写死在_prompt_里() {
        // 🧪 原来这儿写死的是「行走前机器人必须先站立」——
        //    那对**轮式或固定桌面**的机器人**根本不成立**。
        let t = text(true, &[]);
        assert!(t.contains(HINT), "场景给的 body_hint 没进提示词：{t}");
        assert!(!t.contains("必须先站立"), "⛔ 写死的那句还在");

        // ⭐ 换一个身体（比如不会走的桌面摆件）⇒ **说法和工具表都跟着换**
        let other = Catalog {
            body_hint: "我是一个不会移动的桌面摆件，只有一块屏幕。".into(),
            tools: vec![ToolSpec {
                name: "blink",
                desc: "闪一下屏幕",
                params: &[],
                kind: ToolKind::Body,
                estop: false,
            }],
        };
        let b = briefing(&persona(), &state(), &other, true, &[]);
        assert!(b.system.contains("不会移动"), "换身体之后提示词该变：{}", b.system);
        assert!(!b.system.contains(HINT), "⛔ 旧身体的说法还在");
        assert!(b.system.contains("blink"), "新身体的工具没列出来：{}", b.system);
        assert!(!b.system.contains("go"), "⛔ 旧身体的工具还在：{}", b.system);
    }

    // ── ⭐ 提示词和工具表**一起生成**（⛔ 不可能对不上）──

    #[test]
    fn 提示词列的工具和发出去的工具是同一份() {
        let b = briefing(&persona(), &state(), &catalog(HINT), true, &[]);
        for t in &b.tools {
            assert!(b.system.contains(t.name), "⛔ 工具 {} 发出去了却没在提示词里", t.name);
        }
        // ⚠️ 反向也要对：提示词里列的名字，工具表里都得有
        if let Some(list) = b.system.lines().find(|l| l.starts_with("[可用工具]")) {
            for name in list.trim_start_matches("[可用工具] ").split(" · ") {
                assert!(b.tools.iter().any(|t| t.name == name), "⛔ 提示词列了 {name} 却没发出去");
            }
        }
    }

    #[test]
    fn 关掉身体控制之后_一个字都不提身体() {
        let b = briefing(&persona(), &state(), &catalog(HINT), false, &[]);
        assert!(b.system.contains("只能聊天"), "应该明说做不到：{}", b.system);
        assert!(!b.system.contains("[可用工具]"), "⛔ 关掉了还列工具");
        assert!(!b.system.contains("go"), "⛔ 关掉了还提动作名");
        // ⭐ 而且**裁过的工具表**里，能动的那些也不该在
        assert!(!b.tools.iter().any(ToolSpec::moves_body), "⛔ 还能动");
        assert!(b.tools.iter().any(|t| t.estop), "急停该留着");
    }

    #[test]
    fn 没有能动的东西时也明说做不到() {
        // ⚠️ "这个身体没有手脚"（比如只有屏幕）⇒ 也只能聊天
        let only_talk = Catalog {
            body_hint: "我只有一块屏幕。".into(),
            tools: vec![ToolSpec { name: "peek", desc: "读状态", params: &[], kind: ToolKind::Status, estop: false }],
        };
        let b = briefing(&persona(), &state(), &only_talk, true, &[]);
        assert!(b.system.contains("只能聊天"), "{}", b.system);
    }

    // ── 记忆 ──

    #[test]
    fn 记忆会进提示词() {
        let mem = vec![
            Note { text: "用户叫小明".to_string(), source: NoteSource::Memory, score: 0.0 },
            Note { text: "一篇知识库文档".to_string(), source: NoteSource::Knowledge, score: 0.0 },
        ];
        let t = text(true, &mem);
        assert!(t.contains("[关于用户的记忆]"), "{t}");
        assert!(t.contains("用户叫小明"));
        // ⭐ 知识库的**不常驻** —— 它是按需检索的（`recall`）
        assert!(!t.contains("一篇知识库文档"), "⛔ 知识库不该常驻在提示词里");
    }

    #[test]
    fn 没有记忆时整段不出现() {
        assert!(!text(true, &[]).contains("[关于用户的记忆]"));
    }

    #[test]
    fn 空白的记忆不算数() {
        let mem = vec![Note { text: "   ".to_string(), source: NoteSource::Memory, score: 0.0 }];
        assert!(!text(true, &mem).contains("[关于用户的记忆]"));
    }
}
