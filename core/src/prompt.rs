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

/// 人格设定 —— ⭐ 这里是**唯一**该出现"性格"的地方。
#[derive(Debug, Clone)]
pub struct Persona {
    pub name: String,
    /// 人格描述。⚠️ 是**给模型看的散文**，⛔ 不是给代码解析的。
    pub text: String,
    /// 允许动身体吗。⛔ 关掉时提示词里**不许**出现任何"你可以走路"这类话
    /// （说了又做不到 = 模型会开始编）。
    pub can_move: bool,
}

impl Default for Persona {
    fn default() -> Self {
        Self {
            name: "小小白".to_string(),
            text: "你是一个桌面上的小机器人，个子不高，性格好奇、爱聊天。说话简短、口语化。".to_string(),
            can_move: true,
        }
    }
}

/// 组装这一轮的 system 提示词。
///
/// ⚠️ **每轮都重新组装** —— 因为机器人状态（模式 / 电量）和记忆都会变。
pub fn system_prompt(persona: &Persona, state: &BodyState, tools: &[ToolSpec], memories: &[Note]) -> String {
    let mut lines: Vec<String> = Vec::new();

    let text = persona.text.trim();
    if !text.is_empty() {
        lines.push(text.to_string());
    }
    lines.push(format!("你的名字是 {}。", persona.name.trim()));

    // ── 机器人现在什么样 ──
    // ⚠️ 说清是「**实际**在什么模式」，不是"我们想让它去什么模式" —— 差一个字就是两回事
    let mode = if state.mode.trim().is_empty() { "不知道".to_string() } else { state.mode.trim().to_string() };
    lines.push(format!(
        "\n[机器人当前状态] 运动模式：{mode}；电池 {:.2} V",
        state.battery_v
    ));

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
    let body_on = persona.can_move && !tools.is_empty();
    if body_on {
        lines.push(
            "\n[身体控制] 你可以调用工具让自己站立、行走、做动作。\
             行走前机器人必须先站立；**只有用户明确要求时才移动身体**；\
             动作做完用一句话说明你做了什么。"
                .to_string(),
        );
        let names: Vec<&str> = tools.iter().map(|t| t.name).collect();
        lines.push(format!("[可用工具] {}", names.join(" · ")));
    } else {
        // ⭐ 说清楚"你现在不能动" —— ⛔ 不装作能，也不装作没有身体
        lines.push("\n[身体控制] 现在没有可用的身体控制工具，只能聊天。不要说自己能走动或做动作。".to_string());
    }

    lines.join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::TOOLS;

    fn state() -> BodyState {
        BodyState { mode: "stand".to_string(), battery_v: 7.42 }
    }

    #[test]
    fn 名字和人格都进去了() {
        let p = Persona::default();
        let text = system_prompt(&p, &state(), TOOLS, &[]);
        assert!(text.contains("小小白"), "没有名字：{text}");
        assert!(text.contains("爱聊天"), "没有人格：{text}");
    }

    #[test]
    fn 状态进去了_而且说的是实际模式() {
        let p = Persona::default();
        let text = system_prompt(&p, &state(), TOOLS, &[]);
        assert!(text.contains("stand"), "没有模式：{text}");
        assert!(text.contains("7.42"), "没有电量：{text}");
    }

    #[test]
    fn 模式不知道时如实说不知道() {
        let p = Persona::default();
        let s = BodyState { mode: String::new(), battery_v: 0.0 };
        assert!(system_prompt(&p, &s, TOOLS, &[]).contains("不知道"));
    }

    #[test]
    fn 关掉动身体之后_一个字都不提身体() {
        let p = Persona { can_move: false, ..Persona::default() };
        let text = system_prompt(&p, &state(), TOOLS, &[]);
        assert!(text.contains("不要说自己能走动"), "应该明说做不到：{text}");
        assert!(!text.contains("[可用工具]"), "⛔ 关掉了还列工具：{text}");
        assert!(!text.contains("robot_walk"), "⛔ 关掉了还提工具名：{text}");
    }

    #[test]
    fn 模型不支持工具时也明说做不到() {
        // ⭐ 模型不支持 function calling（tools 被清空）时，
        //    提示词不能还写着"你可以调工具" —— 那样它会开始编
        let p = Persona::default();
        let text = system_prompt(&p, &state(), &[], &[]);
        assert!(text.contains("只能聊天"), "应该明说只能聊天：{text}");
        assert!(!text.contains("[可用工具]"));
    }

    #[test]
    fn 记忆会进提示词() {
        let mem = vec![
            Note { text: "用户叫小明".to_string(), source: NoteSource::Memory, score: 0.0 },
            Note { text: "一篇知识库文档".to_string(), source: NoteSource::Knowledge, score: 0.0 },
        ];
        let text = system_prompt(&Persona::default(), &state(), TOOLS, &mem);

        assert!(text.contains("[关于用户的记忆]"), "记忆那一段没出来：{text}");
        assert!(text.contains("用户叫小明"));
        // ⭐ 知识库的**不常驻** —— 它是按需检索的（`recall`），塞进提示词只会占地方
        assert!(!text.contains("一篇知识库文档"), "⛔ 知识库不该常驻在提示词里");
    }

    #[test]
    fn 没有记忆时整段不出现() {
        let text = system_prompt(&Persona::default(), &state(), TOOLS, &[]);
        assert!(!text.contains("[关于用户的记忆]"), "空的时候不该出现这一段");
    }

    #[test]
    fn 空白的记忆不算数() {
        let mem = vec![Note { text: "   ".to_string(), source: NoteSource::Memory, score: 0.0 }];
        let text = system_prompt(&Persona::default(), &state(), TOOLS, &mem);
        assert!(!text.contains("[关于用户的记忆]"), "只有空白记忆时也不该出现这一段");
    }

    #[test]
    fn 开了工具就把名字列出来() {
        let p = Persona::default();
        let text = system_prompt(&p, &state(), TOOLS, &[]);
        assert!(text.contains("robot_walk"), "没列工具名：{text}");
        assert!(text.contains("robot_estop"), "没列工具名：{text}");
    }
}
