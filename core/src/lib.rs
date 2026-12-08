//! # brain-core —— 大脑的**纯逻辑**
//!
//! 听懂/看懂 → 想 → 指挥身体。这一层只管**想和决定**，⛔ 不碰网络、不碰硬件、不碰 JSON。
//!
//! ## 两个接口（⭐ 这一层最重要的东西）
//!
//! | 接口 | 对谁 | 谁实现 |
//! |---|---|---|
//! | [`port::Llm`] | 大模型（云 API / 本地） | `device/` |
//! | [`port::Body`] | **小脑**（50 Hz 控制循环） | `device/`（将来接 robotd 的控制面） |
//! | [`port::Notebook`] | **长期记忆 + 知识库** | `device/`（要落盘） |
//! | [`port::Voice`] | **嗓子**（文本 → 语音） | `device/`（走 TTS 端点） |
//! | [`port::Ear`] | **耳朵**（语音 → 文本） | `device/`（走 ASR 端点） |
//!
//! ⭐ **接口住在这里**（高层定义它需要的），实现住在 `device/` —— 这是依赖倒置，
//! 和 radxa_platform 把 [`RobotIo`] 放在 `core` 是同一个决定。
//!
//! 它换来三件事：
//!
//! 1. ⭐ **同一份大脑代码，板上 / 宿主机都能跑** —— 放哪是**部署决定**，不是架构决定
//! 2. ⭐ **脱机可测**：`device::fake` 那两个假实现一插，整条链路在宿主机上 `cargo test`
//! 3. 换大模型供应商 = 换一个实现，**core 一个字不改**
//!
//! [`RobotIo`]: https://github.com/Aaronlu1/radxa_platform
//!
//! ## 边界（⛔ 别越界）
//!
//! - 大脑给的是**意图**（站/走/动作/停），⛔ **不是关节角** ——
//!   50 Hz 的平衡是**小脑自己的事**，大脑不该、也做不到参与。
//! - 「-1 对应多少 m/s」「超出训练分布会摔」是**小脑**的账（它才是最后那道闸）。

pub mod brain;
pub mod eval;
pub mod notes;
pub mod port;
pub mod prompt;
pub mod tools;
/// WebSocket 协议（RFC 6455）—— ⭐ 纯字节逻辑（帧的边界/掩码/分片最容易写错，所以能单测）
pub mod ws;

pub use brain::{Brain, TurnReport};
pub use eval::{Check, Case};
pub use notes::{rank, tokenize};
pub use port::{
    Body, BodyState, Ear, Heard, Intent, Llm, LlmOutcome, Msg, NoEar, NoNotebook, NoVoice, Note, NoteSource, Notebook,
    Param, ParamKind, Role, Session, SessionEvent, SESSION_IN_RATE, SESSION_OUT_RATE, ToolCall, ToolSpec, Value, Voice,
};
pub use prompt::{briefing, Briefing, Persona};
