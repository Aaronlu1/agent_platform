//! ⭐⭐ **场景样例：一个身体长什么样 + 它会什么** —— ⚠️ **样例，⛔ 不是平台的规定**。
//!
//! # ⭐ 这一层为什么存在
//!
//! > 起因：用户 2026-12-06 —— *"后续的硬件会有差异，比如小小白是有手的，
//! > 我的落地应用不一定有手"*。
//!
//! 🧪 这些词汇**原来写在 `core/` 里**（`pub const TOOLS` / `MODES` / `GESTURES`，
//!    还有一句「用**双臂和头**做一个拟人动作」）⇒ ⛔ **"场景假设混进了平台层"**。
//!    ⇒ 2026-12-07 那一刀（「方案 C」）把它们搬到了这儿：
//!      `Intent` 只剩 `Estop` 和 `Act{动作名, 参数}`，**动作名和参数表由场景给**。
//!
//! ⭐ **判据（能背的那一句）**：**"有手没手"是【场景】的差异，⛔ 不是【平台】的规定。**
//!    ⇒ 换一个落地应用 = **换这一份**；`core` **一个字都不改**
//!      （🧪 机械查：`tools/check-layers.sh` 的 **D 条** —— `core` 里出现形态名词就红）。
//!
//! # ⚠️⚠️ `body_hint` 是**形态假设唯一的家**
//!
//! 它原来写死在 `prompt.rs` 里（「行走前机器人**必须先站立**」）—— 🧪 那对
//! **轮式 / 固定桌面 / 只有屏幕**的机器人**根本不成立**。⇒ 现在那句话**由场景给**。
//!
//! ⚠️ 而且它是**写进提示词**的散文 —— 所以它必须说清"**这个身体不能干什么**"，
//!    ⛔ 不然模型会开始编（"我能挥手"）。
//!
//! # 📌 两份样例（⚠️ 都是**样例**，速率/时长那些数是**暂定的**）
//!
//! | 样例 | 形态 | 有手吗 | 说明 |
//! |---|---|---|---|
//! | [`xiaoxiaobai`] | 桌面双足 + 双臂 | ✅ 有（挥手 / 比心） | 本工程一直在用的那台 |
//! | [`microduck`] | **鸭形双足**（两条腿 + 颈/头/嘴） | ⛔ **没有** | ⭐ 参考实现 `microduck` 的形态 |
//!
//! ⭐ 这两份**摆在一起**就是那句判据的证据：同一个 `Brain`、同一个安全门、同一套引擎 ——
//!    **换一份目录，它就只认新身体的动作**。

use brain_core::port::{Param, ParamKind, ToolKind, ToolSpec};
use brain_core::prompt::Persona;
use brain_core::tools::Catalog;

// ─────────────────────────── 样例一：小小白 ───────────────────────────

/// ⭐ **小小白的人格**（⚠️ 性格 / 说话方式 —— ⛔ **能力不写在这儿**，那归 [`XIAOXIAOBAI_BODY`]）。
///
/// ⚠️ 它**原来写死在 `core::prompt::Persona::default()` 里** —— 🧪 2026-12-07 搬出来的：
///    拿 microduck 的目录去聊，它**自称「小小白」**（因为"你是谁"被平台层预置了）。
pub fn xiaoxiaobai_persona() -> Persona {
    Persona {
        name: "小小白".to_string(),
        text: "你是一个桌面上的小机器人，个子不高，性格好奇、爱聊天。说话简短、口语化。".to_string(),
        can_move: true,
    }
}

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

// ─────────────────── 样例二：microduck（**没有手**那个身体）───────────────────
//
// ⭐ 为什么拿它当第二份：它是**参考实现**里那个真身体，而且
//    **形态差异够大**（⛔ 没有手）—— 正好检验那一刀是不是真搬干净了。
//
// ⚠️ 下面这些**形态事实**是从两处查来的（⛔ 不是我编的）：
//    ① `radxa_platform/cmemory/03-本板实例.md`：
//       「**15 × 飞特 HD1910 舵机** + 结构件 | 关节（**左腿 5 / 颈头嘴 5 / 右腿 5**）」
//    ② 参考实现 `~/microduck/README.md`：
//       *"A tiny **biped** robot … **It walks**"* · *"It **sits**, **kicks a ball**,
//       **gets back up**, **picks things up** (beak to the floor), quacks"*
//       （它的「卸力」叫 **limp** —— ⭐ 正好对上我们的 `Intent::Estop`）
//
// ⚠️⚠️ **但"速率 / 时长 / 头能转多少"这些是【暂定】的**（本工程量不到小脑那侧）——
//    按 `core/src/tools.rs` 那条分工：**归一化区间是大脑自己的契约**，
//    "-1 对应多少 m/s / 会不会摔"是**小脑**的账。⛔ 别把下表当成实测值。

/// ⭐ **microduck 的人格**（⚠️ 性格 —— ⛔ **"我没有手"那条能力归 [`MICRODUCK_BODY`]**）。
///
/// ⚠️ 名字和性格**都是样例**：microduck 是**参考实现**里那个身体，
///    这个产品叫什么由**用它的产品**自己定。
pub fn microduck_persona() -> Persona {
    Persona {
        name: "小鸭子".to_string(),
        text: "你是一只桌面上的小鸭子机器人：说话简短、口语化，有点憨，爱点头。".to_string(),
        can_move: true,
    }
}

/// microduck 的身体是什么样的（⚠️ **形态假设全归这一句**，⛔ 不是平台的规定）。
pub const MICRODUCK_BODY: &str = "\
我是一个约 25 厘米高的小鸭子机器人：两条腿（每条 5 个舵机）、\
脖子连着脑袋和一张嘴（5 个舵机），一共 15 个舵机。\
⚠️ **我没有手**（也没有轮子）—— 想表达什么就**用头和嘴**；我会走、会坐下，\
摔倒了能自己爬起来，也能低头用嘴叼地上的东西。";

/// ⛔ microduck 的头能做哪些姿态（⚠️ **场景给的** —— 那是**没有手**的身体表达情绪的地方）。
pub const DUCK_HEADS: &[&str] = &["left", "right", "nod", "up", "down"];

/// ⭐ **microduck 那份目录** —— ⚠️ **换身体 = 换这个函数**，⛔ `core` 一个字不改。
///
/// ⚠️ 注意**和上一份的差别**（⭐ 这些差别**全在这一处**，core 那侧一个字都没动）：
///
/// | | 小小白 | microduck |
/// |---|---|---|
/// | 名字 | `robot_walk` / `robot_gesture` | `duck_walk` / `duck_head` —— ⭐ **场景自己起的** |
/// | 参数 | `vx` · **`vy`** · `vtheta` · `seconds` | `vx` · `vtheta` · `seconds`（⛔ **没有 `vy`**） |
/// | 打招呼 | `robot_gesture`（挥手 / 比心） | ⛔ **没有这个工具** ⇒ 它**用头**（`duck_head`） |
/// | 安全出口 | `robot_estop` | `duck_estop`（⭐ 名字不同、**去处一样**：`Estop`） |
pub fn microduck() -> Catalog {
    Catalog::new(
        MICRODUCK_BODY,
        vec![
            ToolSpec {
                // ⚠️ 没有 `vy`：两条腿**不侧着挪**。
                //    ⚠️ 这是**这个身体**的取舍（⛔ core 不知道"两条腿不能横着走"这回事）；
                //    真要它横着挪，那是**小脑**的账。
                name: "duck_walk",
                desc: "迈步走一段时间后停下。不填的速度按 0 算。",
                params: &[P_VX, P_VTHETA, P_SECONDS],
                kind: ToolKind::Body,
                estop: false,
            },
            ToolSpec {
                name: "duck_head",
                desc: "转 / 点 / 抬 头（左右晃、点头、抬头、低头）。\
                       ⚠️ **我没有手，表达情绪就靠它**；⛔ 只在用户明确要求时用，别自己拿它打招呼。",
                params: &[Param { name: "pose", desc: "哪一下", kind: ParamKind::Pick(DUCK_HEADS), required: true }],
                kind: ToolKind::Body,
                estop: false,
            },
            // ⚠️ 下面这几件都是**这个身体**的：名字里有 `duck`，
            //    而 `core` **一个都不认识** —— 它只把它们原样转给 [`brain_core::port::Body`]。
            ToolSpec {
                name: "duck_sit",
                desc: "坐下休息（腿收起来）。想再走就先让它站起来。",
                params: &[],
                kind: ToolKind::Body,
                estop: false,
            },
            ToolSpec {
                name: "duck_get_up",
                desc: "摔倒 / 坐姿之后自己爬起来，回到站姿。",
                params: &[],
                kind: ToolKind::Body,
                estop: false,
            },
            ToolSpec {
                name: "duck_peck",
                desc: "低头用嘴把地上的东西叼起来。",
                params: &[],
                kind: ToolKind::Body,
                estop: false,
            },
            // ⛔ 安全出口 —— ⚠️ 名字和上一份不一样，但**去处一样**（`Estop`）
            ToolSpec {
                name: "duck_estop",
                desc: "急停：立刻卸力（microduck 那边叫 limp）。只在明确要求或明显危险时用。",
                params: &[],
                kind: ToolKind::Body,
                estop: true,
            },
        ],
    )
}

// ─────────────────────────── 判据用的两份 ───────────────────────────
//
// ⭐ 这一组钉的是**这一刀的意义本身**：同一个引擎、同一套规则，
//    ⛔ 而"换一份目录"就是"换一个身体"。

#[cfg(test)]
mod tests {
    use super::*;
    use brain_core::port::{ToolCall, Value};

    #[test]
    fn 两份目录都不认识对方的动作() {
        let xxb = xiaoxiaobai();
        let duck = microduck();
        // ⛔ 没有手 ⇒ 没有 robot_gesture（⭐ 而且它**根本不会出现在工具表里**）
        assert!(duck.find("robot_gesture").is_none(), "⛔ 没手却给了手势工具");
        assert!(xxb.find("duck_walk").is_none(), "⛔ 小小白不该认识鸭子的动作");
        assert!(duck.find("robot_walk").is_none(), "⛔ 鸭子不该认识小小白那套名字");
    }

    #[test]
    fn 两份都自动带上平台那几件() {
        for c in [xiaoxiaobai(), microduck()] {
            // ⭐ 平台能力**与形态无关** ⇒ 两份都自动带上（⛔ 不用每个场景各写一遍）
            for t in ["robot_get_status", "memory_save", "recall"] {
                assert!(c.find(t).is_some(), "平台工具 {t} 没了");
            }
            assert!(!c.body_hint.trim().is_empty(), "body_hint 不能空 —— 空着模型会编");
        }
    }

    #[test]
    fn 鸭子那份要说清自己没有手() {
        // ⚠️ 这是**写进提示词**那句话 ⇒ 它必须**明说不能干什么**，⛔ 不然模型会编
        let c = microduck();
        assert!(c.body_hint.contains("没有手"), "{}", c.body_hint);
        assert!(c.tools.iter().any(|t| t.name == "duck_head"), "没有手就得有别的表达方式");
    }

    #[test]
    fn 急停两份都有_而且名字各是各的() {
        for (c, estop) in [(xiaoxiaobai(), "robot_estop"), (microduck(), "duck_estop")] {
            let got: Vec<&str> = c.tools.iter().filter(|t| t.estop).map(|t| t.name).collect();
            assert_eq!(got, vec![estop], "⛔ 安全出口必须**有且只有一个**");
            // ⭐ 而且它**不跟着"能不能动身体"那个开关走**
            assert!(c.enabled(false).iter().any(|t| t.estop), "⛔ 急停被裁掉了");
        }
    }

    #[test]
    fn 参数表也是场景给的_鸭子没有_vy() {
        // ⭐⛔ 这一条就是"core 不认识动作"的证据：**参数集不一样，而 core 一个字没改**
        let duck = microduck();
        let walk = duck.find("duck_walk").expect("鸭子会走");
        let names: Vec<&str> = walk.params.iter().map(|p| p.name).collect();
        assert_eq!(names, vec!["vx", "vtheta", "seconds"]);
        // ⛔ 拿小小白那套参数喂鸭子 ⇒ 参数校验要拒（因为 `vy` **不在这张表里**）
        let call = ToolCall::new("duck_walk").arg("vy", Value::Num(0.3)).arg("seconds", Value::Num(2.0));
        let why = walk.check(&call).unwrap_err();
        assert!(why.contains("vy"), "⛔ 不认识的参数要拒：{why}");
    }
}
