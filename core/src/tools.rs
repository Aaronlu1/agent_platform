//! 工具表 + **安全门**。
//!
//! ⭐ 模型说的话到这里就截止了：`action_of()` 是**唯一**能把"工具调用"变成"意图"的地方。
//!    过不去就 `Err`，⛔ **绝不产生"半个意图"**。
//!
//! ## ⭐⭐ 一个来源，两处用（这条是本文件的重点）
//!
//! ```text
//!                    ┌──────────────────┐
//!                    │  TOOLS 的参数表   │  ← 唯一来源
//!                    └────────┬─────────┘
//!              ┌──────────────┴──────────────┐
//!              ▼                             ▼
//!   模型的 JSON Schema                安全门的校验
//!   （device 那边转出来）             （ToolSpec::check）
//! ```
//!
//! ⛔ **两处各写一份的话，加了参数忘了校验 = 静默放行** ——
//!    模型可以塞一个没校验的值进来，而没人会发现。
//! ⭐ 所以本文件末尾有一条**机械判据**：扫全表，逐个参数弄坏一次，
//!    **每个都必须被拒**。加了工具/参数而没接上校验，那条测试当场红。
//!
//! ## ⚠️ 分工（这条容易搞混，写下来）
//!
//! | 谁校验什么 | 在哪 |
//! |---|---|
//! | **大脑自己的契约**：归一化区间 `-1..1` · 模式白名单 · 时长上限 | ⭐ 这里（参数表） |
//! | **物理与训练分布**：`-1` 对应多少 m/s · 超了会不会摔 · 电量够不够 | **小脑**（它才是最后那道闸） |
//!
//! ⛔ 两边都要有 —— 这不是重复，是**两道不同的闸**。

use crate::port::{Intent, Param, ParamKind, ToolCall, ToolSpec};

/// 允许的运动模式 —— ⛔ **白名单**。
///
/// ⚠️ 这张表同时是：`robot_set_mode` 的 `enum` 参数 + 校验用的白名单。同一个常量。
pub const MODES: &[&str] = &["stand", "walk", "skate", "gymnastics", "peek"];

/// 一期认识的手势。
///
/// ⚠️ **这张表是暂定的** —— 真正的手势库（几十种拟人动作）还没搬过来。
///    到时候换掉这里就行，⛔ 别处不用动（因为参数表是唯一来源）。
pub const GESTURES: &[&str] = &["wave", "bow", "heart", "cheer", "stretch", "random"];

/// 归一化速度的区间。⚠️ 这是**大脑自己的契约**，不是物理量。
const UNIT: ParamKind = ParamKind::Num { min: -1.0, max: 1.0 };
/// 单次行走的时长区间 [秒]。
const SECONDS: ParamKind = ParamKind::Num { min: 0.5, max: 10.0 };

const P_VX: Param = Param {
    name: "vx",
    desc: "前后：正数向前，负数向后（-1..1 的比例）",
    kind: UNIT,
    required: false,
};
const P_VY: Param = Param {
    name: "vy",
    desc: "左右：正数向左，负数向右（-1..1 的比例）",
    kind: UNIT,
    required: false,
};
const P_VTHETA: Param = Param {
    name: "vtheta",
    desc: "转向：正数逆时针，负数顺时针（-1..1 的比例）",
    kind: UNIT,
    required: false,
};
const P_SECONDS: Param = Param {
    name: "seconds",
    desc: "走多久（秒），0.5–10",
    kind: SECONDS,
    required: true,
};

/// 给模型看的工具表。
///
/// ⚠️ 加工具时问一句：**它是不是又要动身体？**
///    动身体的话，[`action_of`] 里必须同时有一条，否则它是个"说了不做"的工具。
pub const TOOLS: &[ToolSpec] = &[
    ToolSpec {
        name: "robot_get_status",
        desc: "读机器人当前的运动模式与电量。（只读，不动身体）",
        params: &[],
    },
    ToolSpec {
        name: "robot_set_mode",
        desc: "切换运动模式：stand 站立保持 · walk 行走模式（之后用 robot_walk 移动）· \
               skate 滑行（只能向前和转弯）· gymnastics 广播体操（约 46 秒，做完回到原地站着）· \
               peek 偷看（约 15 秒，做完回到行走模式）。",
        params: &[Param {
            name: "mode",
            desc: "要切到哪个模式",
            kind: ParamKind::Pick(MODES),
            required: true,
        }],
    },
    ToolSpec {
        name: "robot_walk",
        desc: "以给定速度走一段时间后停下。不填的速度按 0 算。",
        params: &[P_VX, P_VY, P_VTHETA, P_SECONDS],
    },
    ToolSpec {
        name: "robot_gesture",
        desc: "用双臂和头做一个拟人动作（打招呼、表达情绪等）。",
        params: &[Param {
            name: "name",
            desc: "做哪个动作",
            kind: ParamKind::Pick(GESTURES),
            required: true,
        }],
    },
    ToolSpec {
        name: "robot_stop",
        desc: "立即停止行走，原地站立。",
        params: &[],
    },
    ToolSpec {
        name: "robot_estop",
        desc: "急停：立刻卸力。只在明确要求或明显危险时用。",
        params: &[],
    },
    // ── 笔记本（⛔ 不动身体）──
    ToolSpec {
        name: "memory_save",
        desc: "把一条**关于用户的长期信息**记下来（名字、喜好、习惯、约定、重要日期）。\
               一次一条，简短（不超过 30 字左右）。⛔ 不要拿它记流水账或闲聊内容。",
        params: &[Param {
            name: "text",
            desc: "要记住的那一句",
            kind: ParamKind::Text,
            required: true,
        }],
    },
    ToolSpec {
        name: "recall",
        desc: "在**长期记忆**和**知识库**里查找。用户问起以前说过、聊过、存过的事时用。\
               查不到就如实说没查到 —— ⛔ 不要凭印象编一个。",
        params: &[Param {
            name: "query",
            desc: "要找的事的关键词（简短、具体）",
            kind: ParamKind::Text,
            required: true,
        }],
    },
];

/// 按名字找工具。
pub fn find(name: &str) -> Option<&'static ToolSpec> {
    TOOLS.iter().find(|t| t.name == name)
}

/// 这个工具会不会**动身体**？
///
/// ⚠️ 加工具时要回来判一次 —— 判错的症状是"关掉了还能动"或"该能动的动不了"。
/// ⭐ 有判据钉着：`每个工具都判过动不动身体`（本文件末尾）。
pub fn moves_body(name: &str) -> bool {
    match name {
        // ⛔ 急停**不算**"动身体" —— 它是安全出口，⛔ 永远不许被裁掉。
        //    （"关掉身体控制"是"别自己乱动"，不是"连停都不许停"。）
        "robot_estop" => false,
        "robot_set_mode" | "robot_walk" | "robot_gesture" | "robot_stop" => true,
        // 只读的、记笔记的：都不算
        _ => false,
    }
}

/// 按开关裁剪工具表。
///
/// ⭐ **提示词和工具表要用同一个开关** —— 提示词里写着"你可以走路"、
///    而工具表里没有走路工具 = 模型会开始编。
/// ⚠️ `can_move = false` 时 [`TOOLS`] 里的**动身体**那些被拿掉，
///    **只读的和急停留着**。
pub fn enabled(can_move: bool) -> Vec<ToolSpec> {
    TOOLS
        .iter()
        .copied()
        .filter(|t| can_move || !moves_body(t.name))
        .collect()
}

/// 一次工具调用的**去处**。
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// 要动身体 —— 产生一个意图。
    Move(Intent),
    /// 只读机器人状态 —— 不动身体，回一段话给模型。
    ReadStatus,
    /// 记一条关于用户的长期事实（⛔ 不动身体）。
    Remember,
    /// 查记忆 / 知识库（⛔ 不动身体）。
    Recall,
}

/// ⭐ **安全门**：工具调用 → 去处。不合法就 `Err`。
///
/// 顺序很重要：**先查表（[`ToolSpec::check`]），再解读**。
/// ⛔ 两条不许破的：
/// 1. **未知工具名要拒** —— 不然模型的幻觉会变成一个"看起来做了"的结果
/// 2. **急停永远不被挡** —— 它是安全出口，⛔ 不许有任何前置条件
///    （⚠️ 它本来也就没有参数，所以参数校验挡不到它）
pub fn action_of(call: &ToolCall) -> Result<Action, String> {
    let spec = find(&call.name).ok_or_else(|| format!("没有这个工具「{}」", call.name))?;

    // ⭐ 第一道：参数（只查那一张表 —— schema 和校验同一份来源）
    spec.check(call)?;

    // 第二道：解读成意图
    match call.name.as_str() {
        "robot_get_status" => Ok(Action::ReadStatus),

        "robot_set_mode" => {
            let name = required_str(call, "mode")?;
            Ok(Action::Move(Intent::SetMode { name }))
        }

        "robot_walk" => Ok(Action::Move(Intent::Walk {
            vx: call.num("vx").unwrap_or(0.0),
            vy: call.num("vy").unwrap_or(0.0),
            wtheta: call.num("vtheta").unwrap_or(0.0),
            seconds: call.num("seconds").ok_or("seconds 缺失（⚠️ 校验漏了？）")?,
        })),

        "robot_gesture" => Ok(Action::Move(Intent::Gesture { name: required_str(call, "name")? })),

        "robot_stop" => Ok(Action::Move(Intent::Stop)),

        // ⛔ 安全出口：**没有任何前置条件**
        "robot_estop" => Ok(Action::Move(Intent::Estop)),

        // ── 笔记本（不动身体）──
        "memory_save" => Ok(Action::Remember),
        "recall" => Ok(Action::Recall),

        // 表里有、但这里没接 —— 说明有人加了工具忘了改这儿
        other => Err(format!("工具「{other}」还没接上（加了工具忘了改 action_of？）")),
    }
}

/// 取一个必填的字符串参数。
///
/// ⚠️ 走到这儿 `check` 已经查过了，正常**取不到** ——
///    但 ⛔ 不用 `unwrap()`：大脑里 panic 是不能接受的，宁可回一个明确的内部错误。
fn required_str(call: &ToolCall, key: &str) -> Result<String, String> {
    call.text(key).map(str::to_string).ok_or_else(|| format!("{key} 缺失（⚠️ 校验漏了？）"))
}

// ─────────────────────── ⭐ 判据：schema 和校验不许漂 ───────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::Value;

    /// 造一个**全都合法**的调用 —— 判据从它出发，每次只弄坏一处。
    fn valid_call(spec: &ToolSpec) -> ToolCall {
        let mut c = ToolCall::new(spec.name);
        for p in spec.params {
            let v = match p.kind {
                // ⚠️ 取下界：区间是闭的，所以它一定合法
                ParamKind::Num { min, .. } => Value::Num(min),
                ParamKind::Pick(list) => Value::Str(list[0].to_string()),
                // ⚠️ 自由文本：非空就行
                ParamKind::Text => Value::Str("测试用的".to_string()),
            };
            c = c.arg(p.name, v);
        }
        c
    }

    #[test]
    fn 每个工具的合法调用都能过() {
        for spec in TOOLS {
            assert!(spec.check(&valid_call(spec)).is_ok(), "{} 的合法调用被拒了", spec.name);
        }
    }

    #[test]
    fn 每个工具都能被解读成动作() {
        for spec in TOOLS {
            assert!(action_of(&valid_call(spec)).is_ok(), "{} 没接进 action_of", spec.name);
        }
    }

    // ── ⭐⭐ 下面两条是"不许漂"的核心：扫全表，逐个参数弄坏 ──

    #[test]
    fn 必填缺了必须被拒_每个工具逐个验() {
        for spec in TOOLS {
            for p in spec.params.iter().filter(|p| p.required) {
                let mut c = valid_call(spec);
                c.args.retain(|(k, _)| k != p.name);
                assert!(
                    spec.check(&c).is_err(),
                    "⛔ {}.{} 是必填，缺了竟然过了",
                    spec.name,
                    p.name
                );
            }
        }
    }

    #[test]
    fn 越界或白名单外的值必须被拒_每个参数逐个验() {
        for spec in TOOLS {
            for p in spec.params {
                let bad: Value = match p.kind {
                    ParamKind::Num { max, .. } => Value::Num(max + 1.0), // 上界之外
                    ParamKind::Pick(_) => Value::Str("绝对不存在的值".to_string()),
                    // ⚠️ 自由文本的"坏值"是**空串**（`check` 就该把它拒掉）
                    ParamKind::Text => Value::Str("   ".to_string()),
                };
                let mut c = valid_call(spec);
                for pair in c.args.iter_mut() {
                    if pair.0 == p.name {
                        pair.1 = bad.clone();
                    }
                }
                assert!(
                    spec.check(&c).is_err(),
                    "⛔ {}.{} 喂了坏值竟然过了",
                    spec.name,
                    p.name
                );
            }
        }
    }

    #[test]
    fn 不认识的参数必须被拒() {
        for spec in TOOLS {
            let c = valid_call(spec).arg("瞎编的参数", Value::Num(1.0));
            assert!(spec.check(&c).is_err(), "⛔ {} 收了不认识的参数", spec.name);
        }
    }

    #[test]
    fn 类型不对必须被拒() {
        // robot_walk 的 seconds 要数字，给字符串
        let c = ToolCall::new("robot_walk").arg("seconds", Value::Str("两秒".to_string()));
        let err = action_of(&c).unwrap_err();
        assert!(err.contains("要的是数字"), "实际：{err}");

        // robot_set_mode 的 mode 要字符串，给数字
        let c = ToolCall::new("robot_set_mode").arg("mode", Value::Num(1.0));
        let err = action_of(&c).unwrap_err();
        assert!(err.contains("要的是字符串"), "实际：{err}");
    }

    #[test]
    fn 未知工具名被拒() {
        let err = action_of(&ToolCall::new("robot_fly")).unwrap_err();
        assert!(err.contains("没有这个工具"), "实际：{err}");
    }

    #[test]
    fn 不填的速度按零算() {
        // ⭐ 模型只说"往前走"时不该报错 —— 可选参数缺席是合法的
        let c = ToolCall::new("robot_walk").arg("seconds", Value::Num(2.0));
        match action_of(&c).unwrap() {
            Action::Move(Intent::Walk { vx, vy, wtheta, seconds }) => {
                assert_eq!((vx, vy, wtheta, seconds), (0.0, 0.0, 0.0, 2.0));
            }
            other => panic!("应该是 Walk，实际 {other:?}"),
        }
    }

    #[test]
    fn 急停没有参数_也永远不被参数校验挡() {
        match action_of(&ToolCall::new("robot_estop")).unwrap() {
            Action::Move(Intent::Estop) => {}
            other => panic!("应该是 Estop，实际 {other:?}"),
        }
    }

    // ── 裁剪开关 ──

    #[test]
    fn 动不动身体的判断和真实行为对得上() {
        // ⭐ 这条把"分类"钉在"行为"上 —— 加了新工具却忘了判，
        //    或者判反了，这里当场红。
        for spec in TOOLS {
            let really_moves = matches!(action_of(&valid_call(spec)), Ok(Action::Move(_)));
            // ⛔ 急停是唯一例外：它确实产生一个 Move 意图，但**不算"动身体"**
            //    —— 它是安全出口，不许被裁掉。
            let expect = really_moves && spec.name != "robot_estop";
            assert_eq!(
                moves_body(spec.name),
                expect,
                "⛔ {} 的 moves_body 判错了（真实行为是 {really_moves}）",
                spec.name
            );
        }
    }

    #[test]
    fn 关掉身体控制之后_只读的和急停还在() {
        let kept: Vec<&str> = enabled(false).iter().map(|t| t.name).collect();

        assert!(kept.contains(&"robot_estop"), "⛔ 急停被裁掉了 —— 它是安全出口");
        assert!(kept.contains(&"robot_get_status"), "只读的该留着");

        for gone in ["robot_walk", "robot_set_mode", "robot_gesture", "robot_stop"] {
            assert!(!kept.contains(&gone), "⛔ {gone} 没被裁掉");
        }
    }

    #[test]
    fn 开着的时候一个工具都不少() {
        assert_eq!(enabled(true).len(), TOOLS.len());
    }
}
