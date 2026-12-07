//! 假大脑 / 假躯体 —— ⭐ 本工程的**地基判据**就架在这两个上面。
//!
//! > **不联网、不用密钥、不上板**：整条「说话 → 工具 → 意图」链路能在宿主机上 `cargo test`。
//!
//! ⚠️ 它的分量和 `radxa_platform` 的假躯体一样：
//!    它把「提示词 / 工具表 / 规划」这一大块，**从"只能上板试"变成"宿主机上可回归"**。
//!
//! ⛔ **两个假实现都不许"猜"**：
//! - `FakeLlm` 只吐**你脚本里写好的**东西，脚本用完就吐空 —— ⛔ 不自己编一个回答
//! - `FakeBody` 只**记账**，不做任何解释 —— 它记的就是判据要断言的那个真相

use std::collections::VecDeque;

use brain_core::port::{
    Body, BodyState, Intent, Llm, LlmOutcome, Msg, Param, ParamKind, Role, ToolCall, ToolKind, ToolSpec, Value,
};
use brain_core::tools::Catalog;

// ─────────────────────────── 假大脑 ───────────────────────────

/// 脚本化的 LLM：喂进去一串"它该怎么回答"，它按顺序吐出来。
///
/// ⚠️ 脚本用完了就吐**空产出**（不说话、不调工具）—— 于是调度循环自然结束。
///    ⛔ 不是吐一个"我不知道"（那是编的）。
#[derive(Debug, Default)]
pub struct FakeLlm {
    script: VecDeque<LlmOutcome>,
    /// 被问过几次 —— 判据用它断言"没有多余的一轮"。
    pub turns: usize,
    /// ⭐ 它每次被问时**看到的那一整份对话**（含 system 提示词）——
    /// 判据用它断言"提示词真的送出去了、而且带上了机器人状态"。
    pub seen: Vec<Vec<Msg>>,
    /// 回声模式（见 [`FakeLlm::echo`]）。
    echo: bool,
}

impl FakeLlm {
    pub fn new(script: Vec<LlmOutcome>) -> Self {
        Self { script: script.into(), turns: 0, seen: Vec::new(), echo: false }
    }

    /// ⭐ 一个**只会重复你说的话**的假大脑 —— 专门用来验**管道通不通**
    /// （网页能不能提交、提示词有没有刷新、历史留没留住）。
    ///
    /// ⛔ **它不是智能** —— 回的话前面顶着「（假大脑回声）」，
    ///    免得有人（包括三个月后的你）把它当成真回答。
    pub fn echo() -> Self {
        Self { echo: true, ..Self::default() }
    }

    /// 一轮只回话、不动身体（模拟"聊两句"）。
    pub fn say(text: &str) -> Self {
        Self::new(vec![LlmOutcome { text: text.to_string(), calls: Vec::new() }])
    }

    /// 一轮调一个工具，然后回一句话（模拟最常见的形状）。
    pub fn calls(name: &str, args: Vec<(&str, Value)>) -> Self {
        Self::calls_then(name, args, "好嘞，看我的。")
    }

    /// 同上，但**第二句由你给**。
    ///
    /// ⭐ 负向场景用它：让模型在**收到拒绝之后改口**（"哎呀，这个我做不了"）——
    ///    这样演示里读得出来「被拒 → 变回话给模型 → 模型改口」这条机制，
    ///    ⛔ 而不是"嘴上说好嘞、身体没动"那种看着像 bug 的形状。
    pub fn calls_then(name: &str, args: Vec<(&str, Value)>, reply: &str) -> Self {
        let mut call = ToolCall::new(name);
        for (k, v) in args {
            call = call.arg(k, v);
        }
        Self::new(vec![
            LlmOutcome { text: String::new(), calls: vec![call] },
            LlmOutcome { text: reply.to_string(), calls: Vec::new() },
        ])
    }

    /// 一轮里同时调好几个工具。
    pub fn multi(calls: Vec<ToolCall>) -> Self {
        Self::new(vec![
            LlmOutcome { text: String::new(), calls },
            LlmOutcome { text: "都办好了。".to_string(), calls: Vec::new() },
        ])
    }

    /// 每轮都要工具、永远不要停 —— 专门用来测**轮次上限**。
    pub fn stuck(name: &str, rounds: usize) -> Self {
        Self::new((0..rounds).map(|_| LlmOutcome { text: String::new(), calls: vec![ToolCall::new(name)] }).collect())
    }
}

impl Llm for FakeLlm {
    fn chat(&mut self, msgs: &[Msg], _tools: &[ToolSpec]) -> Result<LlmOutcome, String> {
        self.turns += 1;
        self.seen.push(msgs.to_vec());

        if self.echo {
            let last = msgs
                .iter()
                .rev()
                .find(|m| m.role == Role::User)
                .map(|m| m.text.clone())
                .unwrap_or_default();
            return Ok(LlmOutcome { text: format!("（假大脑回声）{last}"), calls: Vec::new() });
        }

        Ok(self.script.pop_front().unwrap_or_default())
    }
}

// ─────────────────────────── 假躯体 ───────────────────────────

/// 假躯体：把收到的意图**按顺序记下来**，供判据断言。
#[derive(Debug, Default)]
pub struct FakeBody {
    /// ⭐ 真正下发成功的意图 —— **判据就断言这个**。
    pub intents: Vec<Intent>,
    /// 设成 `Some(原因)` 就模拟"小脑拒绝"（比如电量低）。
    pub refuse: Option<String>,
}

impl FakeBody {
    pub fn new() -> Self {
        Self::default()
    }

    /// 一个会拒绝的小脑。
    pub fn refusing(why: &str) -> Self {
        Self { intents: Vec::new(), refuse: Some(why.to_string()) }
    }
}

impl Body for FakeBody {
    fn state(&self) -> BodyState {
        // ⚠️ 固定值 —— 判据要能复现，假实现**不许**有随机性。
        BodyState { mode: "stand".to_string(), battery_v: 7.4 }
    }

    fn command(&mut self, intent: &Intent) -> Result<(), String> {
        // ⛔ 急停连"假的小脑"都不许挡 —— 这条要能在判据里钉住。
        if let Some(why) = &self.refuse {
            if !matches!(intent, Intent::Estop) {
                return Err(why.clone());
            }
        }
        self.intents.push(intent.clone());
        Ok(())
    }
}

// ─────────── ⭐ 小小白那份「目录」—— ⚠️ **一个样例**，⛔ 不是平台的规定 ───────────
//
// ⭐⭐ 这一份就是「**双足 + 双臂**」那个身体的词汇表。
//
// ⚠️ 它**曾经写在 `core/src/tools.rs` 里**（`pub const TOOLS` + `MODES` + `GESTURES`
//    + 一句「用**双臂和头**做一个拟人动作」）—— 🧪 2026-12-07 搬出来的。
//    起因：用户说 *"后续的硬件会有差异，比如小小白是有手的，我的落地应用不一定有手"*。
//    ⇒ 换一个落地应用（**没有手** / 轮式 / 固定桌面）**换掉这一份就行**，
//      ⛔ `core` 一个字都不用改。
//
// ⚠️⚠️ **`body_hint` 是形态假设唯一的家** ——
//    原来那句话写死在 `prompt.rs` 里（"行走前机器人必须先站立"），
//    那对**轮式或固定桌面**的机器人**根本不成立**。
//
// ⚠️ 为什么它住在 `device/` 而不是 `core/`：
//    ⭐ 它**是"这个身体"的描述**，和 [`FakeBody`] 是**一对**
//      （一个替身的身体 + 那个身体会什么）。
//    🧪 而且 `tools/check-features.sh` 那条"`core` 里不许出现形态名词"
//       ⇒ 放 `core` 就通不过了。

/// 小小白的身体是什么样的（⚠️ **形态假设全归这一句**）。
pub const XIAOXIAOBAI_BODY: &str = "\
我是一台桌面上的小双足机器人：能站起来、能走、穿了滑板鞋能滑行，\
有一对能挥手比心的小手臂，头能左右转。走路之前必须先站好。";

/// ⛔ 小小白的**运动模式**（⚠️ **场景给的** —— `skate` 要「滑板鞋」那个外设）。
pub const MODES: &[&str] = &["stand", "walk", "skate", "gymnastics", "peek"];
/// ⛔ 小小白的**手势**（⚠️ **都要手**）。
pub const GESTURES: &[&str] = &["wave", "bow", "heart", "cheer", "stretch", "random"];

// ⚠️ 归一化速度的区间 —— 这是**大脑自己的契约**（换身体不用改）；
//    "-1 对应多少 m/s" 才是**场景/小脑**的账。
const UNIT: ParamKind = ParamKind::Num { min: -1.0, max: 1.0 };
const SECONDS: ParamKind = ParamKind::Num { min: 0.5, max: 10.0 };

const P_VX: Param = Param { name: "vx", desc: "前后：正数向前，负数向后（-1..1 的比例）", kind: UNIT, required: false };
const P_VY: Param = Param { name: "vy", desc: "左右：正数向左，负数向右（-1..1 的比例）", kind: UNIT, required: false };
const P_VTHETA: Param = Param { name: "vtheta", desc: "转向：正数逆时针，负数顺时针（-1..1 的比例）", kind: UNIT, required: false };
const P_SECONDS: Param = Param { name: "seconds", desc: "走多久（秒），0.5–10", kind: SECONDS, required: true };

/// ⭐ **小小白那份目录** —— 平台那几件 + **这个身体会的**。
///
/// ⚠️ 换一个身体：**换掉这个函数就行**，⛔ `core` 不动。
/// ⭐ 尤其**没有手**的场景：把 `robot_gesture` 拿掉即可 ——
///    ⛔ 它**根本不会出现**在模型能看见的工具表里（而不是出现了再报错）。
pub fn xiaoxiaobai() -> Catalog {
    Catalog::new(
        XIAOXIAOBAI_BODY,
        vec![
            ToolSpec {
                name: "robot_set_mode",
                desc: "切换运动模式：stand 站立保持 · walk 行走模式（之后用 robot_walk 移动）· \
                       skate 滑行（只能向前和转弯）· gymnastics 广播体操（约 46 秒，做完回到原地站着）· \
                       peek 偷看（约 15 秒，做完回到行走模式）。",
                params: &[Param { name: "mode", desc: "要切到哪个模式", kind: ParamKind::Pick(MODES), required: true }],
                kind: ToolKind::Body,
                estop: false,
            },
            ToolSpec {
                name: "robot_walk",
                desc: "以给定速度走一段时间后停下。不填的速度按 0 算。",
                params: &[P_VX, P_VY, P_VTHETA, P_SECONDS],
                kind: ToolKind::Body,
                estop: false,
            },
            ToolSpec {
                // ⚠️ 这句原来是「……（打招呼、表达情绪等）」—— 🧪 它**在招**：
                //    真模型实测（2026-12-07）只说了一句「你好呀」，它就自己挥了手
                //    （`make eval` 的 `识数` 那条 **0/3**）。⇒ ⭐ 工具描述也是给模型看的提示词，
                //    所以这条"别自己来"也得写在这儿（同 `core/src/prompt.rs` 那句加硬的约束）。
                name: "robot_gesture",
                desc: "用双臂和头做一个拟人动作。⚠️ 只在用户明确要求时用；\
                       ⛔ 别自己拿它打招呼、寒暄或表达情绪。",
                params: &[Param { name: "name", desc: "做哪个动作", kind: ParamKind::Pick(GESTURES), required: true }],
                kind: ToolKind::Body,
                estop: false,
            },
            ToolSpec { name: "robot_stop", desc: "立即停止行走，原地站立。", params: &[], kind: ToolKind::Body, estop: false },
            // ⛔ 安全出口 —— ⛔ 永远不许被裁掉
            ToolSpec {
                name: "robot_estop",
                desc: "急停：立刻卸力。只在明确要求或明显危险时用。",
                params: &[],
                kind: ToolKind::Body,
                estop: true,
            },
        ],
    )
}
