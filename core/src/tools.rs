//! 工具表 + **安全门**。
//!
//! ⭐ 模型说的话到这里就截止了：`action_of()` 是**唯一**能把"工具调用"变成"意图"的地方。
//!    过不去就 `Err`，⛔ **绝不产生"半个意图"**。
//!
//! ⚠️ 分工（这条容易搞混，写下来）：
//!
//! | 谁校验什么 | 在哪 |
//! |---|---|
//! | **大脑自己的契约**：归一化区间 `-1..1` · 模式白名单 · 时长上限 | ⭐ 这里 |
//! | **物理与训练分布**：`-1` 对应多少 m/s · 超了会不会摔 · 电量够不够 | **小脑**（它才是最后那道闸） |
//!
//! ⛔ 两边都要有 —— 这不是重复，是**两道不同的闸**。

use crate::port::{Intent, ToolCall, ToolSpec};

/// 给模型看的工具表。
///
/// ⚠️ 一期**只有这些**。加工具时问一句：**它是不是又要动身体？**
///    动身体的话，[`action_of`] 里必须同时有一条，否则它是个"说了不做"的工具。
pub const TOOLS: &[ToolSpec] = &[
    ToolSpec { name: "robot_get_status", desc: "读机器人当前的运动模式与电量。（只读，不动身体）" },
    ToolSpec {
        name: "robot_set_mode",
        desc: "切换运动模式：stand 站立保持 · walk 行走模式（之后用 robot_walk 移动）· \
               skate 滑行（只能向前和转弯）· gymnastics 广播体操（约 46 秒，做完回到原地站着）· \
               peek 偷看（约 15 秒，做完回到行走模式）。",
    },
    ToolSpec {
        name: "robot_walk",
        desc: "以给定速度走一段时间后停下。速度是 -1..1 的比例：正 vx 向前，正 vy 向左，正 vtheta 逆时针转。",
    },
    ToolSpec { name: "robot_gesture", desc: "用双臂和头做一个拟人动作（打招呼、表达情绪等）。" },
    ToolSpec { name: "robot_stop", desc: "立即停止行走，原地站立。" },
    ToolSpec { name: "robot_estop", desc: "急停：立刻卸力。只在明确要求或明显危险时用。" },
];

/// 允许的模式名 —— ⛔ **白名单**，不在里面的直接拒。
///
/// ⚠️ 这张表要和 `robot_set_mode` 的说明**一起改** ——
///    模型是按说明填的，说明里写了而这里没有 = 它一定会被拒。
pub const MODES: &[&str] = &["stand", "walk", "skate", "gymnastics", "peek"];

/// 速度指令的归一化上界。
const UNIT_MAX: f64 = 1.0;
/// `robot_walk` 的时长区间 [秒]。
const SECONDS: (f64, f64) = (0.5, 10.0);

/// 一次工具调用的**去处**。
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// 要动身体 —— 产生一个意图。
    Move(Intent),
    /// 只读 —— 不动身体，回一段话给模型。
    ReadStatus,
}

/// ⭐ **安全门**：工具调用 → 去处。不合法就 `Err`。
///
/// ⛔ 两条不许破的：
/// 1. **未知工具名要拒** —— 不然模型的幻觉会变成一个"看起来做了"的结果
/// 2. **急停永远不被挡** —— 它是安全出口，⛔ 不许有任何前置条件
pub fn action_of(call: &ToolCall) -> Result<Action, String> {
    match call.name.as_str() {
        // ── 只读 ──
        "robot_get_status" => Ok(Action::ReadStatus),

        // ── 动身体 ──
        "robot_set_mode" => {
            let name = call.text("mode").ok_or("缺少参数 mode（要一个字符串）")?;
            if !MODES.contains(&name) {
                return Err(format!("不认识的模式「{name}」，只能是 {}", MODES.join(" / ")));
            }
            Ok(Action::Move(Intent::SetMode { name: name.to_string() }))
        }

        "robot_walk" => {
            let vx = unit(call, "vx")?;
            let vy = unit(call, "vy")?;
            let wtheta = unit(call, "vtheta")?;
            let seconds = call.num("seconds").ok_or("缺少参数 seconds（要一个数字）")?;
            if !(SECONDS.0..=SECONDS.1).contains(&seconds) {
                return Err(format!("seconds={seconds} 超出 {}..{}", SECONDS.0, SECONDS.1));
            }
            Ok(Action::Move(Intent::Walk { vx, vy, wtheta, seconds }))
        }

        "robot_gesture" => {
            let name = call.text("name").ok_or("缺少参数 name（要一个字符串）")?;
            if name.trim().is_empty() {
                return Err("name 是空的".to_string());
            }
            Ok(Action::Move(Intent::Gesture { name: name.to_string() }))
        }

        "robot_stop" => Ok(Action::Move(Intent::Stop)),

        // ⛔ 安全出口：**没有任何前置条件**
        "robot_estop" => Ok(Action::Move(Intent::Estop)),

        other => Err(format!("没有这个工具「{other}」")),
    }
}

/// 取一个归一化速度参数。缺省当 0（模型只说"往前走"时不该报错）。
fn unit(call: &ToolCall, key: &str) -> Result<f64, String> {
    let v = call.num(key).unwrap_or(0.0);
    if !(-UNIT_MAX..=UNIT_MAX).contains(&v) {
        return Err(format!("{key}={v} 超出归一化区间 -{UNIT_MAX}..{UNIT_MAX}"));
    }
    Ok(v)
}
