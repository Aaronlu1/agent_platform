//! 安全门（**工具调用 → 意图**）+ 一个身体会什么（[`Catalog`]）。
//!
//! # ⭐⭐ 这个文件原来有一张**写死的工具表**，现在**没有了**
//!
//! 🧪 2026-12-07 之前，这里是 `pub const TOOLS: &[ToolSpec] = &[…]` ——
//!    里面写着 `robot_walk` / `robot_gesture` / `MODES = [stand, walk, skate, …]` /
//!    `GESTURES = [wave, bow, heart, …]`，还有一句
//!    「用**双臂和头**做一个拟人动作」。
//!
//! ⚠️ 那**全是"双足 + 双臂"那个身体形态的词汇** —— 而 `core` 的规矩是
//!    「**换设备、换平台都不改**」。
//!    ⇒ ⛔ **"场景假设"混进了"平台层"**（起因：用户说"后续的硬件会有差异"）。
//!
//! ⇒ 现在这份文件里：
//!
//! | 留在这儿 | 搬走了 |
//! |---|---|
//! | ⭐ [`action_of`]（安全门）· [`Catalog`]（**类型**） | ⛔ 那张工具表本身 ⇒ **场景**给 |
//! | ⭐ 那三种**平台能力**（读状态/记/查）的**去处** | ⛔ `MODES` / `GESTURES` / 工具名 |
//!
//! ⭐ **判据**：`core/src/` 里**不许出现形态名词**（`hand`/`arm`/`leg`/`walk`/`head`…）——
//!    🧪 它是 `tools/check-layers.sh` 的 **D 条**（在 `make check` 里），
//!    而且**负向验过**（往 core 里塞一个 `"robot_walk"` ⇒ 退出码 **2** 并报出那一行）。
//!
//! # ⚠️ 这一刀把什么**搬到了场景**
//!
//! 原来 `action_of` 里那 **37 行** `match call.name.as_str() { "robot_walk" => … }` ——
//! ⛔ **不是消失了，是搬到了 [`crate::port::Body`] 的实现里**。
//! ⭐ **那才是它该在的地方**："走"是什么意思，只有**懂那个身体的人**知道。

use crate::port::{Intent, Param, ParamKind, ToolCall, ToolKind, ToolSpec};

/// ⭐ **一个身体会什么** —— ⚠️ **场景给的**。
///
/// ⚠️ 它住在 `core` 只是**因为类型要有个家** —— 里面**一个具体的身体都没有**。
///    样例在 `device::scenario`（小小白 / microduck —— ⚠️ **都是样例**，⛔ 不是平台的规定）。
#[derive(Debug, Clone, PartialEq)]
pub struct Catalog {
    /// ⭐ **写进提示词的"这个身体是什么样"**。
    ///
    /// ⚠️⚠️ **形态假设全归它** —— 比如"我有个屏幕和一对小手臂""我能走路但不会飞"。
    ///    ⛔ 原来这句话写死在 [`crate::prompt`] 里（"行走前机器人必须先站立"）——
    ///    那对**轮式或固定桌面**的机器人**根本不成立**。
    pub body_hint: String,
    pub tools: Vec<ToolSpec>,
}

impl Catalog {
    /// ⭐ **平台自己的能力工具** —— ⚠️ **所有场景都一样**，⛔ 不需要每个场景各写一遍。
    ///
    /// ⚠️ 判据：这三件**与身体形态无关**（读身体状态 / 记事 / 查资料）——
    ///    换个身体（有没有手、轮式还是双足）**它们一个字都不用改**。
    ///    ⇒ ⭐ 所以它们**留在这儿是对的**；⛔ 不是"又混进了形态假设"。
    pub fn platform_tools() -> Vec<ToolSpec> {
        vec![
            ToolSpec {
                name: "robot_get_status",
                desc: "读机器人当前的运动模式与电量。（只读，不动身体）",
                params: &[],
                kind: ToolKind::Status,
                estop: false,
            },
            ToolSpec {
                name: "memory_save",
                // ⚠️ `desc` 也是**给模型看的提示词** —— 🧪 2026-12-08 加硬过最后那半句：
                //    原来只写着"记什么"（记名字、喜好…），**没写"必须真调"** ⇒ 真跑时
                //    小鸭子那条它**三次都只回**「小鸭子记住了！（点点头）」**一次都没调**
                //    （`make eval SCENARIO=microduck` 的 `记名字` **0/3**；小小白那边是好的）。
                //    ⭐ 所以点名写死：**让你记就必须真调**，⛔ 嘴上说不算。
                desc: "把一条**关于用户的长期信息**记下来（名字、喜好、习惯、约定、重要日期）。\
                       ⭐ **用户让你「记住」时，必须真调一次这个工具** —— ⛔ 只回一句\
                       「我记住了」而不调，等于没记（下次问你你就答不上来）。\
                       一次一条，简短（不超过 30 字左右）。⛔ 不要拿它记流水账或闲聊内容。",
                params: &[Param { name: "text", desc: "要记住的那一句", kind: ParamKind::Text, required: true }],
                kind: ToolKind::Remember,
                estop: false,
            },
            ToolSpec {
                name: "recall",
                // ⚠️ `desc` 也是**给模型看的提示词** —— 🧪 2026-12-08 加硬过：
                //    原来只写着"用户问起**以前**说过/存过的事时用" ⇒ 它答"食堂什么时候开"时
                //    觉得那不算"以前的事"，**压根没查**，直接说「我还不知道呢」
                //    （`make eval` 的 `查资料` 那条 **0/3** 稳定挂 —— 🧪 资料**明明**已经喂进去了）。
                //    ⭐ 加硬成"**不确定又可能被存过就先查**"，同时**点名不查闲聊** ——
                //    ⛔ 不然它会反过来把打招呼、天气这种也查一遍（`识数` 那条要的是 0 次调用）。
                desc: "在**长期记忆**和**知识库**里查找。⭐ **凡是你不知道、又可能被存过的事**\
                       （资料、时间、地点、数字、人名这类）**先查一下再回答** —— ⛔ 别直接说不知道。\
                       ⚠️ 打招呼、天气这种**闲聊不用查**。查不到就如实说没查到 —— ⛔ 不要凭印象编一个。",
                params: &[Param {
                    name: "query",
                    desc: "要找的事的关键词（简短、具体）",
                    kind: ParamKind::Text,
                    required: true,
                }],
                kind: ToolKind::Recall,
                estop: false,
            },
        ]
    }

    /// ⭐ **组装一份目录**：平台那几件（[`Catalog::platform_tools`]）+ **这个身体会的**。
    ///
    /// ⚠️ `body_hint` 是**写进提示词的"这个身体是什么样"** —— ⚠️ **形态假设全归它**。
    ///    ⛔ 它**不能为空**：空着的话模型不知道自己的身体长什么样，会开始编。
    pub fn new(body_hint: impl Into<String>, body_tools: Vec<ToolSpec>) -> Self {
        let mut tools = Self::platform_tools();
        tools.extend(body_tools);
        Self { body_hint: body_hint.into(), tools }
    }

    /// 按开关裁剪。
    ///
    /// ⛔ **急停永远留着** —— "关掉身体控制"的意思是"**别自己乱动**"，
    ///    ⛔ 不是"**连停都不许停**"。
    pub fn enabled(&self, can_move: bool) -> Vec<ToolSpec> {
        self.tools
            .iter()
            .filter(|t| can_move || !t.moves_body())
            .cloned()
            .collect()
    }

    pub fn find(&self, name: &str) -> Option<&ToolSpec> {
        self.tools.iter().find(|t| t.name == name)
    }
}

impl ToolSpec {
    /// ⭐ **它会不会动身体**（裁剪开关按它判）。
    ///
    /// ⚠️ 急停**不算** —— 见 [`Catalog::enabled`] 的注释。
    pub fn moves_body(&self) -> bool {
        self.kind == ToolKind::Body && !self.estop
    }
}

/// 一次工具调用的**去处**。
///
/// ⚠️ 四个里**只有 [`Action::Act`] 是场景的** —— 其余三个是**平台自己的能力**。
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// ⭐ **场景的一个动作**（含急停）—— 转给 [`crate::port::Body`]。
    Act(Intent),
    /// 读身体状态（[`crate::port::Body::state`]）—— ⭐ 平台能力。
    ReadStatus,
    /// 记一条 —— ⭐ 平台能力。
    Remember,
    /// 查 —— ⭐ 平台能力。
    Recall,
}

/// ⭐⭐ **安全门**：工具调用 → 去处。不合法就 `Err`。
///
/// # 现在只剩**两道**（原来是三道）
///
/// | | 查什么 | 哪儿来的 |
/// |---|---|---|
/// | **1** | 工具名**在不在表里** | 场景给的那张表 |
/// | **2** | 参数合不合法 | ⭐ [`ToolSpec::check`] —— **从参数表机械来的** |
/// | ~~3~~ | ~~这个动作是什么意思~~ | ⛔ **没了** —— 那是场景的 `Body::command` 的事 |
///
/// ⭐ 少了第 3 道 ⇒ **"加了工具忘了改 `action_of`"那个坑从根上没了**
/// （原来是"两张表要对上"，现在是"一张表"）。
///
/// ⛔ 两条不许破的：
/// 1. **未知工具名要拒** —— 不然模型的幻觉会变成一个"看起来做了"的结果
/// 2. **急停永远不被挡** —— 它是安全出口，⛔ 不许有任何前置条件
pub fn action_of(tools: &[ToolSpec], call: &ToolCall) -> Result<Action, String> {
    let spec = tools
        .iter()
        .find(|t| t.name == call.name)
        .ok_or_else(|| format!("没有这个工具「{}」", call.name))?;

    // ⛔ **安全出口**：⚠️ 连参数都不查（它本来就没有参数）—— 它不许有任何前置条件
    if spec.estop {
        return Ok(Action::Act(Intent::Estop));
    }

    // ⭐ 参数校验（只查那张参数表 —— schema 和校验**同一份来源**）
    spec.check(call)?;

    Ok(match spec.kind {
        // ⭐ **场景的动作**：core ⛔ 不认识它，原样转下去
        ToolKind::Body => Action::Act(Intent::Act { name: call.name.clone(), args: call.args.clone() }),
        ToolKind::Status => Action::ReadStatus,
        ToolKind::Remember => Action::Remember,
        ToolKind::Recall => Action::Recall,
    })
}

// ─────────────────────── 判据：schema 和校验不许漂 ───────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::port::{Param, ParamKind, Value};

    /// ⚠️ **判据用的**工具表 —— ⛔ 它**不在 `core` 的非测试代码里**（那才是这一刀的目的）。
    /// ⭐ 这里随便造几个"长得像那么回事"的名字就够，因为它们对 `core` **没有意义**。
    const T_MODES: &[&str] = &["one", "two", "three"];
    const T_GESTURES: &[&str] = &["a", "b"];

    const P_SECONDS: Param = Param {
        name: "seconds",
        desc: "多久",
        kind: ParamKind::Num { min: 0.5, max: 10.0 },
        required: true,
    };
    const P_SPEED: Param = Param {
        name: "v",
        desc: "多快",
        kind: ParamKind::Num { min: -1.0, max: 1.0 },
        required: false,
    };
    const P_MODE: Param = Param {
        name: "mode",
        desc: "哪个模式",
        kind: ParamKind::Pick(T_MODES),
        required: true,
    };
    const P_PICK: Param = Param {
        name: "name",
        desc: "哪个",
        kind: ParamKind::Pick(T_GESTURES),
        required: true,
    };
    const P_TEXT: Param = Param {
        name: "text",
        desc: "一句话",
        kind: ParamKind::Text,
        required: true,
    };

    fn tools() -> Vec<ToolSpec> {
        vec![
            ToolSpec { name: "go", desc: "动一动", params: &[P_SPEED, P_SECONDS], kind: ToolKind::Body, estop: false },
            ToolSpec { name: "pose", desc: "摆个姿势", params: &[P_PICK], kind: ToolKind::Body, estop: false },
            ToolSpec { name: "shape", desc: "换个形状", params: &[P_MODE], kind: ToolKind::Body, estop: false },
            ToolSpec { name: "halt", desc: "停", params: &[], kind: ToolKind::Body, estop: false },
            ToolSpec { name: "panic", desc: "急停", params: &[], kind: ToolKind::Body, estop: true },
            ToolSpec { name: "peek", desc: "读状态", params: &[], kind: ToolKind::Status, estop: false },
            ToolSpec { name: "note", desc: "记一条", params: &[P_TEXT], kind: ToolKind::Remember, estop: false },
            ToolSpec { name: "lookup", desc: "查", params: &[P_TEXT], kind: ToolKind::Recall, estop: false },
        ]
    }

    /// 造一个**全都合法**的调用 —— 判据从它出发，每次只弄坏一处。
    fn valid_call(spec: &ToolSpec) -> ToolCall {
        let mut c = ToolCall::new(spec.name);
        for p in spec.params {
            let v = match p.kind {
                ParamKind::Num { min, .. } => Value::Num(min),
                ParamKind::Pick(list) => Value::Str(list[0].to_string()),
                ParamKind::Text => Value::Str("测试用的".to_string()),
            };
            c = c.arg(p.name, v);
        }
        c
    }

    // ── ⭐ 平台能力那三种：去处由 `kind` 定，⛔ 不由名字猜 ──

    #[test]
    fn 四种去处各自走对() {
        let t = tools();
        let go = t.iter().find(|s| s.name == "go").unwrap();
        assert!(matches!(action_of(&t, &valid_call(go)), Ok(Action::Act(Intent::Act { .. }))));
        let peek = t.iter().find(|s| s.name == "peek").unwrap();
        assert_eq!(action_of(&t, &valid_call(peek)).unwrap(), Action::ReadStatus);
        let note = t.iter().find(|s| s.name == "note").unwrap();
        assert_eq!(action_of(&t, &valid_call(note)).unwrap(), Action::Remember);
        let lookup = t.iter().find(|s| s.name == "lookup").unwrap();
        assert_eq!(action_of(&t, &valid_call(lookup)).unwrap(), Action::Recall);
    }

    #[test]
    fn 场景动作原样转下去_core_不认识它() {
        // ⭐⭐ 这条是这一刀的核心：`core` **不知道** "go" 是什么意思 ——
        //    它只把名字和参数**原样**包给 `Body`。
        let t = tools();
        let go = t.iter().find(|s| s.name == "go").unwrap();
        match action_of(&t, &valid_call(go)).unwrap() {
            Action::Act(Intent::Act { name, args }) => {
                assert_eq!(name, "go");
                assert!(args.iter().any(|(k, _)| k == "seconds"), "参数要原样带过去：{args:?}");
            }
            other => panic!("应该是原样转下去的 Act，实际 {other:?}"),
        }
    }

    #[test]
    fn 急停永远不被挡_而且不许有前置条件() {
        let t = tools();
        // ⚠️ 空参数也算数（它本来就没参数）—— 而且**连参数表都不查**
        assert_eq!(action_of(&t, &ToolCall::new("panic")).unwrap(), Action::Act(Intent::Estop));
    }

    #[test]
    fn 未知工具名被拒() {
        let err = action_of(&tools(), &ToolCall::new("nope")).unwrap_err();
        assert!(err.contains("没有这个工具"), "{err}");
    }

    // ── ⭐ 裁剪：急停不跟着开关走 ──

    #[test]
    fn 关掉身体控制之后_只读的和急停还在() {
        let c = Catalog { body_hint: "测试".into(), tools: tools() };
        let kept: Vec<&str> = c.enabled(false).iter().map(|t| t.name).collect();

        assert!(kept.contains(&"panic"), "⛔ 急停被裁掉了 —— 它是安全出口");
        assert!(kept.contains(&"peek"), "读状态的该留着");
        assert!(kept.contains(&"note") && kept.contains(&"lookup"), "记事/查资料不动身体，该留着");
        for gone in ["go", "pose", "shape", "halt"] {
            assert!(!kept.contains(&gone), "⛔ {gone} 没被裁掉");
        }
    }

    #[test]
    fn 开着的时候一个工具都不少() {
        let c = Catalog { body_hint: "测试".into(), tools: tools() };
        assert_eq!(c.enabled(true).len(), tools().len());
    }

    // ── ⭐⭐ "不许漂"：扫全表，逐个参数弄坏 ──

    #[test]
    fn 每个工具的合法调用都能过() {
        let t = tools();
        for spec in &t {
            assert!(spec.check(&valid_call(spec)).is_ok(), "{} 的合法调用被拒了", spec.name);
        }
    }

    #[test]
    fn 每个工具都能被解读成动作() {
        let t = tools();
        for spec in &t {
            assert!(action_of(&t, &valid_call(spec)).is_ok(), "{} 没接进 action_of", spec.name);
        }
    }

    #[test]
    fn 必填缺了必须被拒_每个工具逐个验() {
        let t = tools();
        for spec in &t {
            for p in spec.params.iter().filter(|p| p.required) {
                let mut c = valid_call(spec);
                c.args.retain(|(k, _)| k != p.name);
                assert!(spec.check(&c).is_err(), "⛔ {}.{} 是必填，缺了竟然过了", spec.name, p.name);
            }
        }
    }

    #[test]
    fn 越界或白名单外的值必须被拒_每个参数逐个验() {
        let t = tools();
        for spec in &t {
            for p in spec.params {
                let bad: Value = match p.kind {
                    ParamKind::Num { max, .. } => Value::Num(max + 1.0),
                    ParamKind::Pick(_) => Value::Str("绝对不存在的值".to_string()),
                    ParamKind::Text => Value::Str("   ".to_string()),
                };
                let mut c = valid_call(spec);
                for pair in c.args.iter_mut() {
                    if pair.0 == p.name {
                        pair.1 = bad.clone();
                    }
                }
                assert!(spec.check(&c).is_err(), "⛔ {}.{} 喂了坏值竟然过了", spec.name, p.name);
            }
        }
    }

    #[test]
    fn 不认识的参数必须被拒() {
        let t = tools();
        for spec in &t {
            let c = valid_call(spec).arg("瞎编的参数", Value::Num(1.0));
            assert!(spec.check(&c).is_err(), "⛔ {} 收了不认识的参数", spec.name);
        }
    }

    #[test]
    fn 类型不对必须被拒() {
        let t = tools();
        let c = ToolCall::new("go").arg("seconds", Value::Str("两秒".to_string()));
        assert!(action_of(&t, &c).unwrap_err().contains("要的是数字"));
        let c = ToolCall::new("shape").arg("mode", Value::Num(1.0));
        assert!(action_of(&t, &c).unwrap_err().contains("要的是字符串"));
    }

    #[test]
    fn 不填的可选参数按零算() {
        let t = tools();
        let c = ToolCall::new("go").arg("seconds", Value::Num(2.0));
        assert!(action_of(&t, &c).is_ok());
    }

    // ── ⭐ 这张表是**场景给的** ⇒ 加动作不用改 core ──

    #[test]
    fn 换一张表就是换一个身体() {
        // ⭐ 这条钉的是"**加/换动作不碰 core**"：
        //    同一个 `action_of`，换一张表 ⇒ 认的动作就变了。
        let mut t = tools();
        t.push(ToolSpec {
            name: "wag",
            desc: "摇尾巴",
            params: &[],
            kind: ToolKind::Body,
            estop: false,
        });
        let c = ToolCall::new("wag");
        assert!(action_of(&t, &c).is_ok(), "新加的动作 core 该照单全收");
        // ⚠️ 而**没有那张表**的时候，同一个名字是不认识的
        let smaller: Vec<ToolSpec> = tools().into_iter().filter(|s| s.name != "go").collect();
        assert!(action_of(&smaller, &valid_call(&tools()[0])).is_err(), "表里没有就不该认");
    }

    #[test]
    fn 空表啥也不认() {
        assert!(action_of(&[], &ToolCall::new("anything")).is_err());
    }
}
