//! 两个接口 + 它们在传的东西。
//!
//! ⚠️ 这个文件是 core 的**边界声明** —— 想加"外部世界"的依赖时，先问：
//! 它是该变成一个 `trait`（那就在这里加），还是该变成一个实现（那在 `device/`）？

// ─────────────────────────── 对话 ───────────────────────────

/// 对话里一条消息的角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

/// 对话里的一条消息。
///
/// ⚠️ **后两个字段是实现逼出来的**（写 `device::llm_http` 时才发现）：
/// OpenAI 兼容协议要求 —— 一条 `tool` 消息必须能**指回**它是哪一次调用的结果，
/// 而那次调用必须出现在**前面某条 assistant 消息的 `tool_calls` 里**。
/// 少了这一对，多工具的回合**对不上号**（模型会收到一条没头没尾的结果）。
///
/// ⭐ 注意：这是**对话的形状**，不是**协议的形状** —— 它不认识 JSON，
/// 转成 JSON 仍然是 `device/` 的事。
#[derive(Debug, Clone, PartialEq)]
pub struct Msg {
    pub role: Role,
    pub text: String,
    /// 只有 `Role::Assistant` 用得上：这一轮它**要调的那些工具**。
    pub tool_calls: Vec<ToolCall>,
    /// 只有 `Role::Tool` 用得上：这条结果**对应哪一次**调用。
    pub tool_call_id: Option<String>,
}

impl Msg {
    fn base(role: Role, text: impl Into<String>) -> Self {
        Self { role, text: text.into(), tool_calls: Vec::new(), tool_call_id: None }
    }
    pub fn system(text: impl Into<String>) -> Self {
        Self::base(Role::System, text)
    }
    pub fn user(text: impl Into<String>) -> Self {
        Self::base(Role::User, text)
    }
    pub fn assistant(text: impl Into<String>) -> Self {
        Self::base(Role::Assistant, text)
    }
    /// ⭐ 助手那一轮**要调的那些工具** —— 必须和后面的
    /// [`Msg::tool_result`] **成对**出现（见本结构体的注释）。
    pub fn assistant_calling(text: impl Into<String>, calls: Vec<ToolCall>) -> Self {
        Self { tool_calls: calls, ..Self::base(Role::Assistant, text) }
    }
    /// ⭐ 一次工具的结果，带着它对应的调用 id。
    pub fn tool_result(call_id: impl Into<String>, text: impl Into<String>) -> Self {
        Self { tool_call_id: Some(call_id.into()), ..Self::base(Role::Tool, text) }
    }
}

// ─────────────────────────── 工具调用 ───────────────────────────

/// 一个工具参数的值。
///
/// ⛔ **故意只有这几种** —— core 里**不出现 JSON**。
///    JSON 的解析 / 生成是**实现层**的事（`device/` 把 JSON 变成这几个类型再交进来）。
///    ⭐ 这条让 core 的零依赖是真的，而不是靠"小心一点"。
#[derive(Debug, Clone, PartialEq)]
pub enum Value {
    Num(f64),
    Str(String),
    Bool(bool),
}

impl From<f64> for Value {
    fn from(v: f64) -> Self {
        Value::Num(v)
    }
}
impl From<&str> for Value {
    fn from(v: &str) -> Self {
        Value::Str(v.to_string())
    }
}
impl From<bool> for Value {
    fn from(v: bool) -> Self {
        Value::Bool(v)
    }
}

/// 模型发起的一次工具调用。
#[derive(Debug, Clone, PartialEq)]
pub struct ToolCall {
    pub id: String,
    pub name: String,
    pub args: Vec<(String, Value)>,
}

impl ToolCall {
    pub fn new(name: impl Into<String>) -> Self {
        Self { id: String::new(), name: name.into(), args: Vec::new() }
    }

    /// 链式加一个参数。
    pub fn arg(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.args.push((key.to_string(), value.into()));
        self
    }

    /// 取一个数字参数。⚠️ 类型不对**当没有一样**（不猜、不转）。
    pub fn num(&self, key: &str) -> Option<f64> {
        self.args.iter().find(|(k, _)| k == key).and_then(|(_, v)| match v {
            Value::Num(n) => Some(*n),
            _ => None,
        })
    }

    /// 取一个字符串参数。⚠️ 同上。
    pub fn text(&self, key: &str) -> Option<&str> {
        self.args.iter().find(|(k, _)| k == key).and_then(|(_, v)| match v {
            Value::Str(s) => Some(s.as_str()),
            _ => None,
        })
    }
}

/// 一个工具参数的**声明**。
///
/// ⭐ 这张表是**唯一来源**：模型的 schema（`device` 那边转成 JSON Schema）
/// 和 安全门的校验（[`ToolSpec::check`]）**都从它来**。
/// ⛔ 判据在 `tools.rs` 里有一条"**不许漂**"的机械检查 ——
/// 两处各写一份的话，加了参数忘了校验就是**静默放行**。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Param {
    pub name: &'static str,
    pub desc: &'static str,
    pub kind: ParamKind,
    pub required: bool,
}

/// 参数能长什么样。⛔ **故意就这几种** —— 和 [`Value`] 一一对得上。
///
/// ⚠️ 这一档是**加工具时逼出来的**（🧪 加 `memory_save` 才发现）：
///    它的 `text` 既没有白名单、也没有区间 —— ⛔ 而"自由文本"不是"不用校验"，
///    **空串必须拒**（存一条空的记忆没有任何意义）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum ParamKind {
    /// 数字，**带区间**（归一化速度 `-1..1` · 时长 `0.5..10` 都是这种）。
    Num { min: f64, max: f64 },
    /// 只能取白名单里的一个 —— 对应 JSON Schema 的 `enum`。
    Pick(&'static [&'static str]),
    /// **自由文本**（⚖️ 没有白名单也没有区间，但⛔ 不许是空的）。
    Text,
}

impl ParamKind {
    /// 给人看的类型名（报错用）。
    pub fn type_name(&self) -> &'static str {
        match self {
            ParamKind::Num { .. } => "数字",
            ParamKind::Pick(_) | ParamKind::Text => "字符串",
        }
    }
}

/// 给模型看的工具说明。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ToolSpec {
    pub name: &'static str,
    pub desc: &'static str,
    pub params: &'static [Param],
    /// ⭐ **这个工具是干什么的** —— ⚠️ **场景填的**（⛔ core 不再靠名字猜）。
    pub kind: ToolKind,
    /// ⛔ **这个工具就是急停** —— ⛔ **永远不许被裁掉**。
    ///
    /// ⚠️ 一个字段两处用，而且**意思一致**：
    /// 1. 裁剪时**跳过**它（"关掉身体控制"是"别自己乱动"，⛔ 不是"连停都不许停"）
    /// 2. 安全门把它变成 [`Intent::Estop`]
    pub estop: bool,
}

/// ⭐ **一个工具的去处** —— ⚠️ **场景填的**，⛔ 不是 core 靠名字猜的。
///
/// ⚠️ 原来这是写死的 `match name { "robot_walk" => Move, "memory_save" => Remember, … }`
///    —— 那就等于"**core 认识那些名字**"。
///    ⇒ 现在它是**数据** ✓ 加一个动作**不用改 core**。
///
/// ⭐ 前四种里，**只有 [`ToolKind::Body`] 是场景的** —— 其余三种是**平台自己的能力**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToolKind {
    /// 动身体 ⇒ 转给 [`Body`]。⚠️ 名字和参数**由场景定**，core 不认识。
    Body,
    /// 读身体状态 ⇒ [`Body::state`]。⭐ 平台能力（`Body` 是 core 的接口）。
    Status,
    /// 记一条关于用户的长期事实 ⇒ [`Notebook::remember`]。⭐ 平台能力。
    Remember,
    /// 查记忆 / 知识库 ⇒ [`Notebook::find`]。⭐ 平台能力。
    Recall,
}

impl ToolSpec {
    pub fn param(&self, name: &str) -> Option<&'static Param> {
        self.params.iter().find(|p| p.name == name)
    }

    /// ⭐ **安全门的第一道：参数校验**。只查 [`ToolSpec::params`] 那一张表。
    ///
    /// ⛔ 三条都不许松：
    /// 1. **必填缺了要拒**
    /// 2. **类型 / 区间 / 白名单不对要拒** —— ⛔ 不静默改成合法值
    ///    （症状是"模型以为它走了，其实没走"，最误导的那一类）
    /// 3. ⭐ **不认识的参数也要拒** —— 模型的幻觉参数⛔ 不许被悄悄忽略掉
    ///    （忽略了 = 用户以为生效了，其实没有）
    pub fn check(&self, call: &ToolCall) -> Result<(), String> {
        for p in self.params {
            match call.args.iter().find(|(k, _)| k == p.name).map(|(_, v)| v) {
                None => {
                    if p.required {
                        return Err(format!("缺少参数 {}", p.name));
                    }
                }
                Some(v) => check_param(p, v)?,
            }
        }
        for (k, _) in &call.args {
            if self.param(k).is_none() {
                return Err(format!("不认识的参数 {k}"));
            }
        }
        Ok(())
    }
}

fn check_param(p: &Param, v: &Value) -> Result<(), String> {
    match (p.kind, v) {
        (ParamKind::Num { min, max }, Value::Num(n)) => {
            if !(min..=max).contains(n) {
                return Err(format!("{}={n} 超出 {min}..{max}", p.name));
            }
        }
        (ParamKind::Pick(list), Value::Str(s)) => {
            if !list.contains(&s.as_str()) {
                return Err(format!("不认识的 {}「{s}」，只能是 {}", p.name, list.join(" / ")));
            }
        }
        // ⚠️ 自由文本也**不是不校验** —— 空的要拒（存一条空记忆没有意义）
        (ParamKind::Text, Value::Str(s)) => {
            if s.trim().is_empty() {
                return Err(format!("{} 是空的", p.name));
            }
        }
        (kind, got) => {
            return Err(format!(
                "{} 要的是{}，给的是{}",
                p.name,
                kind.type_name(),
                value_type_name(got)
            ));
        }
    }
    Ok(())
}

fn value_type_name(v: &Value) -> &'static str {
    match v {
        Value::Num(_) => "数字",
        Value::Str(_) => "字符串",
        Value::Bool(_) => "开关",
    }
}

/// 模型一轮的产出：说的话 + 它要调的工具。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct LlmOutcome {
    pub text: String,
    pub calls: Vec<ToolCall>,
}

// ─────────────────────────── 两个接口 ───────────────────────────

/// ⭐ **接口①：一次对话补全。**
///
/// ⛔ 这是 core 唯一的"外部服务"边界 —— 换供应商 = 换一个实现，**core 一个字不改**。
///
/// ⚠️ 实现要**同步阻塞**（大脑本来就不在实时环里）。
///    流式是**实现层怎么把字吐出来**的事，不影响这个签名 ——
///    先按"一整轮"来，别把流式的复杂度漏进 core。
pub trait Llm {
    fn chat(&mut self, msgs: &[Msg], tools: &[ToolSpec]) -> Result<LlmOutcome, String>;
}

/// ⭐ **给小脑的意图** —— ⛔ **不是关节角**。
///
/// # ⭐⭐ core **只认识一个动词**：急停
///
/// > 起因：用户 2026-12-06 —— *"后续的硬件会有差异，比如小小白是有手的，
/// > 我的落地应用不一定有手"*。
///
/// ⚠️ 原来这里写着 `SetMode` / `Walk{vx,vy,wtheta}` / `Gesture` ——
///    那**全是"双足 + 双臂"那个身体形态的词汇**。
///    ⛔ 换句话说：**"场景假设"混进了"平台层"**（按 `09-软件架构` 那把尺子）。
///
/// ⇒ 现在只剩两种：
///
/// | | 是什么 | 为什么它留在这儿 |
/// |---|---|---|
/// | [`Intent::Estop`] | ⛔ 急停（卸力） | ⭐ **任何有执行器的都要它** —— 平台的**安全出口** |
/// | [`Intent::Act`] | ⭐ **执行一个动作** | 名字和参数**由场景定义**，core ⛔ 不认识，只负责转下去 |
///
/// ⚠️ **"这个动作是什么意思"不在这儿** —— 那是**场景**的 [`Body::command`] 的事。
///    🧪 原来那 37 行 `match name { "robot_walk" => … }` **搬到了场景里**，⛔ 不是消失了。
#[derive(Debug, Clone, PartialEq)]
pub enum Intent {
    /// ⛔ 急停：立刻卸力。
    ///
    /// ⭐ **core 唯一认识的动词** —— 而且**它永远不许被挡**（安全门也不挡它）。
    Estop,
    /// ⭐ **执行一个动作** —— ⚠️ 名字和参数**由场景定义**。
    ///
    /// ⚠️ 代价要说清：**丢了类型安全** —— 编译器不再帮你查"`walk` 有没有 `vx`"。
    ///    ⭐ 改由**参数表**在运行期查（[`ToolSpec::check`]）—— 而它本来就在。
    Act {
        /// 动作名（就是模型调的那个工具名）。
        name: String,
        /// 参数（⚠️ 已经在安全门里校验过了）。
        args: Vec<(String, Value)>,
    },
}

/// 小脑报上来的状态（**只读回读**）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BodyState {
    /// 当前运动模式的**实际**名字。
    /// ⚠️ 是"实际上在什么模式"，不是"我们要它去什么模式" —— 差一个字就是两回事。
    pub mode: String,
    pub battery_v: f64,
}

/// ⭐ **接口④：嗓子**（文本 → 语音）。
///
/// ## ⚠️ 为什么和 [`Llm`] 分开是**故意的**
///
/// 🧪 2026-12-06 量过两件事：
/// 1. `qwen3.8-omni-flash`（HTTP 那个）**只出文本** —— 想要声音就**必然**要再拼一个 TTS
/// 2. 那个 TTS **走的是另一个端点**（原生形状），回来的还是个**预签名 URL**（还要再下一跳）
///
/// ⇒ 所以"说"是一个**独立的、可换的**环节，⛔ 不是模型自带的。
/// 这也是为什么小小白那套的"语音"和"对话"是两条路 —— 不是它设计得复杂，是**现实如此**。
///
/// ## ⚠️ `&self` 而不是 `&mut self`
///
/// 它要能被**多线程共享**（网页上几个人同时点"念出来"）。
/// 需要缓存的实现，自己在里面加锁 —— ⛔ 别把 `&mut` 传染给调用方。
pub trait Voice {
    /// 把一句文本合成语音，返回**音频字节**（wav）。
    fn say(&self, text: &str) -> Result<Vec<u8>, String>;
}

/// ⛔ **没配嗓子时的占位** —— 照样**不静默成功**：说不了就明确说"没配"。
#[derive(Debug, Default)]
pub struct NoVoice;

impl Voice for NoVoice {
    fn say(&self, _text: &str) -> Result<Vec<u8>, String> {
        Err("没配嗓子 —— 说不了".to_string())
    }
}

/// 听出来的一句话（+ 模型白送的几样）。
///
/// ⚠️ `language` / `emotion` **可能有**也可能没有 —— 它们是模型给的**附赠**，
///    ⛔ 不是我们要求的，所以**按可选处理**（别当成一定有）。
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Heard {
    pub text: String,
    /// 语种（比如 `zh`）。
    pub language: Option<String>,
    /// ⭐ **情绪**（比如 `neutral` / `surprised`）—— 机器人可以照着换表情。
    pub emotion: Option<String>,
}

/// ⭐ **接口⑤：耳朵**（语音 → 文本）。
///
/// ⚠️ 和 [`Voice`] 是一对：一个出、一个进。
///    它们**都不在 `Llm` 里** —— 因为量过：语音那条路**走的端点和对话不一样**
///    （见 `cmemory/03-模型与端点.md`）。
///
/// ⚠️ 参数是**整段 wav 的字节**（⛔ 不是路径、也不是流）—— 我们这条路是
///    "说完一段、整段发过去"，不是边说边识别。
///    ⭐ 真要做流式，那是**另一件事**（`qwen3-asr-flash-realtime`，走 WebSocket）。
pub trait Ear {
    fn hear(&self, wav: &[u8]) -> Result<Heard, String>;
}

/// ⛔ **没配耳朵时的占位** —— 照样**不静默成功**：听不了就明确说"没配"。
#[derive(Debug, Default)]
pub struct NoEar;

impl Ear for NoEar {
    fn hear(&self, _wav: &[u8]) -> Result<Heard, String> {
        Err("没配耳朵 —— 听不了".to_string())
    }
}

// ═══════════════════ ⭐⭐ 接口⑥：**会话**（持续双向的语音）════════════════════

/// ⭐ **一条开着的语音会话里会发生的事**。
///
/// ⚠️⚠️ **这里只有"平台认识的那四种"** —— 协议里那些事件名
///    （`response.audio.delta` 之类）是**实现**的事，⛔ 不进 `core`。
///    🧪 2026-12-08 实测那条 realtime 连接上一共 **16 种**事件，
///    它们全被 [`crate::port::Session`] 的实现收进了下面四种。
#[derive(Debug, Clone, PartialEq)]
pub enum SessionEvent {
    /// ⭐ 它**听到**的字 —— 我们灌进去的音频被它转成的文字（**逐段涨**）
    Heard(String),
    /// ⭐ 它**要说**的字（和 [`SessionEvent::Audio`] 是同一件事的两种形式）
    Spoken(String),
    /// ⭐ 它出来的**音频** —— 裸 PCM 16-bit（⚠️ 采样率由实现说了算，见那条 trait 的注释）
    Audio(Vec<i16>),
    /// 它**说完了**（这一轮到此为止）
    Done,
}

/// ⭐⭐ **接口⑥：会话** —— 一条**开着的、双向的**语音通道。
///
/// # ⚠️⚠️ 为什么它⛔ 不塞进 [`Ear`] / [`Voice`]
///
/// | | 形状 |
/// |---|---|
/// | [`Ear`] / [`Voice`] | **一问一答**：整段进去、整段出来 |
/// | **本接口** | ⭐ **持续双向**：管子开着，两边同时在动 |
///
/// ⛔ 硬塞会把两个干净的接口弄脏（同 `docs/实时语音-方案.md` §4 那条）。
///    ⇒ 它单独算**第六个接口**（前五个：Llm · Body · Voice · Ear · Notebook）。
///
/// # ⭐ 它省掉了什么（🧪 2026-12-08 实测）
///
/// 服务端**自己**做断句（VAD）、**自己**出字幕、给的是**裸 PCM**、还**能被打断**。
///    ⇒ 我们这边只要：**灌音频 · 收事件 · 关掉**。
///    ⚠️ 所以本接口**没有 `commit` / `create_response`** 这类动词 —— 那是服务端的事，
///      ⛔ 不是平台的词汇。
///
/// ⭐ 会话**灌进去**的采样率 —— 🧪 实测：那条连接只认这个（⛔ 别的它会听错）。
///    ⚠️ 这是**那条连接**的规矩，⛔ 不是平台的规矩（想换就换个实现）。
pub const SESSION_IN_RATE: u32 = 16_000;
/// ⭐ 会话**吐出来**的采样率 —— 🧪 实测（105600 样本 ≈ 4.4 s）。
pub const SESSION_OUT_RATE: u32 = 24_000;

/// # ⭐ 一条会话要能**连着聊**（⛔ 不是只服务一轮）
///
/// ⚠️ 这条是**给实现的硬要求**：一轮完了（[`SessionEvent::Done`]）之后⛔ **不许把管子封死** ——
///    用户再开口（新一轮）时，事件必须**继续往外发**。
///    🧪 反面教材就是当年的实现：一轮 `Done` 之后**永远不再出事件** ⇒ 第二轮说了话、它毫无反应
///      （⚠️ 症状是"什么都没发生"，最难查的那种）。
///
/// # ⭐ **打断**这件事不用我们管，但要**认得出来**
///
/// 服务端自带 `interrupt_response`（🧪 见 `docs/实时语音-方案.md` §1.3）—— 用户插话时它自己会停。
/// 对我们来说就是：⭐ **新一轮的第一个 [`SessionEvent::Heard`] 到了** ⇒
///   上一轮那点声音**该停了**（壳子该干的事：把上一轮的播放掐掉，⛔ 别让两段声音叠着说）。
///
/// # ⚠️ 采样率这件事：**实现说了算**
///
/// 🧪 实测：**灌进去的要是 16 kHz**（灌 24 kHz 它就听错），**出来的音频是 24 kHz**。
///    ⚠️ 那两个数（[`SESSION_IN_RATE`] / [`SESSION_OUT_RATE`]）**是那条连接的规矩**
///      （⛔ 不是平台的规矩）⇒ 写在这儿当契约，由实现的文档负责（见 `device::ws_session`）。
pub trait Session {
    /// 往里灌一段**裸 PCM**（16 kHz · 单声道 · 16-bit）。
    ///
    /// ⚠️ 灌完**别自己判"说完了"** —— 服务端的 VAD 靠"静音 800 ms"自己断句
    ///    （🧪 实测：喂完就停手 ⇒ 它**什么都不回**；补一段静音才有反应）。
    fn send_audio(&mut self, pcm: &[i16]) -> Result<(), String>;

    /// 等下一个事件（最多等 `wait_ms` 毫秒）。
    ///
    /// * `Ok(Some(ev))` —— 来了一个
    /// * `Ok(None)` —— 这段时间里什么都没来（⚠️ **不是错** —— 同 `Decoder::decode` 那条）
    /// * `Err` —— 管子坏了 / 协议错了
    fn next_event(&mut self, wait_ms: u64) -> Result<Option<SessionEvent>, String>;

    /// 把这条会话收干净（⛔ 别留子进程/半死的连接）。
    fn close(&mut self) -> Result<(), String>;
}

impl Intent {
    /// ⭐ 这个意图是**哪个动作**（急停返回 `"estop"`）。
    ///
    /// ⚠️ 判据用它 —— 而且它是**位置无关**的读法：
    ///    `Intent::Act{"robot_walk"}` 和 `Intent::Estop` 都能问出名字。
    pub fn act_name(&self) -> &str {
        match self {
            Intent::Estop => "estop",
            Intent::Act { name, .. } => name,
        }
    }

    /// ⭐ 取一个**数字**参数（⚠️ 类型不对就当没有，⛔ 不猜）。
    pub fn act_num(&self, key: &str) -> Option<f64> {
        match self {
            Intent::Act { args, .. } => args.iter().find(|(k, _)| k == key).and_then(|(_, v)| match v {
                Value::Num(n) => Some(*n),
                _ => None,
            }),
            Intent::Estop => None,
        }
    }

    /// ⭐ 取一个**字符串**参数。
    pub fn act_text(&self, key: &str) -> Option<&str> {
        match self {
            Intent::Act { args, .. } => args.iter().find(|(k, _)| k == key).and_then(|(_, v)| match v {
                Value::Str(s) => Some(s.as_str()),
                _ => None,
            }),
            Intent::Estop => None,
        }
    }
}

/// 一条查到的东西。
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub text: String,
    pub source: NoteSource,
    /// BM25 的分（⚠️ 只用来排序/展示，⛔ 别拿它当"有多相关"的绝对判断）。
    pub score: f64,
}

/// 这条是从哪儿来的。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteSource {
    /// **长期记忆** —— 关于用户本人的事。
    Memory,
    /// **知识库** —— 资料。
    Knowledge,
}

impl NoteSource {
    pub fn label(&self) -> &'static str {
        match self {
            NoteSource::Memory => "记忆",
            NoteSource::Knowledge => "知识库",
        }
    }
}

/// ⭐ **接口③：笔记本**（长期记忆 + 知识库）。
///
/// ⚠️ 它和 [`Body`] 是**两回事**：`Body` 是"**动身体**"，这个是"**记东西 / 查资料**"。
/// ⛔ 别把它塞进 `Body` —— 那会让假躯体也得学会记事。
///
/// ⚠️ 和 [`Llm`] 的区别：`Llm` 是"外面那个会思考的"，这个是"**我们自己的**笔记本"。
///    所以它**不是**外部服务，是**我们存东西的地方** —— 实现住在 `device`（要落盘）。
pub trait Notebook {
    /// 记一条关于用户的长期事实。
    fn remember(&mut self, text: &str) -> Result<(), String>;

    /// 教它一篇**资料**（进知识库）。
    ///
    /// ⚠️ 和 [`Notebook::remember`] 的分工（⛔ 别混）：
    ///
    /// | | 记什么 | 多长 | 什么时候用 |
    /// |---|---|---|
    /// | `remember` | 关于**用户**的一条事实 | 短（几十字） | ⭐ **常驻**提示词 |
    /// | `learn` | 一篇**资料** | 长（可以几千字） | ⭐ **按需**检索（`recall`） |
    ///
    /// ⛔ 别拿 `learn` 记"用户叫小明"（那会永远检索不到、还白占索引）。
    fn learn(&mut self, title: &str, text: &str) -> Result<(), String>;

    /// `(记忆条数, 知识库篇数)` —— 给页面看的。
    fn stats(&self) -> (usize, usize);

    /// **全部**记忆 —— 提示词要把它们带进去。
    ///
    /// ⚠️ 返回 `Result` 是有意的：读不到就**如实报**，让调用方决定
    ///    （注入提示词这一趟，读不到顶多少几条；但⛔ 不许悄悄当"没有记忆"）。
    fn memories(&self) -> Result<Vec<Note>, String>;

    /// 查（记忆 + 知识库一起查）。
    fn find(&mut self, query: &str, k: usize) -> Result<Vec<Note>, String>;
}

/// ⭐ **没配笔记本时的占位**。
///
/// ⚠️ 为什么要它：给 [`Notebook`] 一个**默认类型参数**，
///    于是 `Brain<L, B>` 这种两个参数的写法不用全改一遍
///    （`Brain<L, B, N = NoNotebook>`）。
///
/// ⛔⛔ **它不静默成功** —— 每条都**明确说"没配"**。
///    静默成功会让模型以为记下了，而实际上一个字都没存。
#[derive(Debug, Default)]
pub struct NoNotebook;

impl Notebook for NoNotebook {
    fn remember(&mut self, _text: &str) -> Result<(), String> {
        Err("没配笔记本 —— 记不下来".to_string())
    }
    fn learn(&mut self, _title: &str, _text: &str) -> Result<(), String> {
        Err("没配笔记本 —— 教不了".to_string())
    }
    fn stats(&self) -> (usize, usize) {
        (0, 0)
    }
    fn memories(&self) -> Result<Vec<Note>, String> {
        Ok(Vec::new())
    }
    fn find(&mut self, _query: &str, _k: usize) -> Result<Vec<Note>, String> {
        Err("没配笔记本 —— 查不了".to_string())
    }
}

/// ⭐ **接口②：对小脑的控制面。**
///
/// 形状照着 radxa_platform `docs/控制层-方案.md` §4 那条边界来
/// （`/state` 读状态 · `/cmd` 下指令），但**这里只定形状，不含传输**。
///
/// ⚠️ 实现**必须能拒绝**：不合法就 `Err`，⛔ 不许"静默改成合法值"。
///    症状是"模型以为它走了，其实没走" —— 属于最误导的那一类。
pub trait Body {
    fn state(&self) -> BodyState;
    fn command(&mut self, intent: &Intent) -> Result<(), String>;
}
