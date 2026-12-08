//! # brain-device —— `core` 那两个接口的**实现**
//!
//! | 模块 | 实现 | 是什么 |
//! |---|---|---|
//! | [`fake`] | [`brain_core::port::Llm`] + [`brain_core::port::Body`] | ⭐ 假大脑 / 假躯体 —— 让整条链路**脱机可测** |
//! | [`json`] | —— | ⭐ **手写的最小 JSON**（⛔ 不引库，理由见那个文件） |
//! | [`b64`] | —— | ⭐ **手写的最小 base64** —— 发图片要编、收 TTS 音频要解 |
//! | [`llm_http`] | [`brain_core::port::Llm`] | ⭐ 真 LLM 客户端（OpenAI 兼容 · 流式 · **传输借 curl**） |
//! | [`notes`] | [`brain_core::port::Notebook`] | ⭐ **落盘的笔记本**（长期记忆 + 知识库） |
//! | [`tts`] | [`brain_core::port::Voice`] | ⭐ **嗓子**（文本 → wav；走 TTS 原生端点 + 下载） |
//! | [`wav`] | —— | ⭐ **最小 WAV 读写** —— 让"浏览器发裸 PCM"这条路**不需要转码** |
//! | [`asr`] | [`brain_core::port::Ear`] | ⭐ **耳朵**（wav → 文本；顺带带出语种和情绪） |
//!
//! ⚠️ 小脑那一侧（[`brain_core::port::Body`] 的真实现）还没写 —— 要等 `radxa_platform` 的动作层。
//!
//! ⛔ 这一层会出现 core 里**不许**出现的东西：JSON · HTTP · TLS · API Key · 串口 · **文件**。
//!    它们全是"外部世界的事实"，属于实现。

// ⭐⭐ **feature = 场景挑组件的开关**（见 `Cargo.toml` 的 `[features]`）。
//    ⚠️ 每个 module 都跟着它的 feature —— 于是"只要某一档"时，
//       别的**根本不进二进制**（资源消耗可控）。

// ── 地基（别的 feature 自己开）──
#[cfg(feature = "transport")]
pub mod transport;
#[cfg(feature = "b64")]
pub mod b64;
#[cfg(feature = "json")]
pub mod json;
#[cfg(feature = "wav")]
pub mod wav;

// ── 能力 ──
#[cfg(feature = "llm")]
pub mod llm_http;
#[cfg(feature = "notes")]
pub mod notes;
#[cfg(feature = "tts")]
pub mod tts;
#[cfg(feature = "asr")]
pub mod asr;
// ⭐ **realtime 会话**（持续双向）—— ⚠️ 形状和 `tts`/`asr`（一问一答）**不一样**：
//    它是"管子开着、两边同时在动"，所以是**单独一档**（见 core::port::Session 的注释）。
#[cfg(feature = "session")]
pub mod ws_session;

// ⛔ 脱机测的地基 —— **故意不做 feature**（小 · 无依赖 · 每个场景的判据都要它）
pub mod fake;

// ⭐ **场景样例**（"这个身体长什么样 + 它会什么 + 它是谁"）—— ⚠️ **样例，⛔ 不是平台的规定**
//    🧪 2026-12-07 从三处搬来的一处：`core/`（`TOOLS`+`MODES`+`GESTURES`）·
//       `fake.rs` · 以及 `core::prompt::Persona::default()`（那里面写死过"小小白"）。
//    现在两位：`xiaoxiaobai`（有手）· `microduck`（**没有手**）—— 各带**一份目录 + 一份人格**。
//    ⭐ 换一个落地应用 = **换这一份**；`core` 一个字不改。
pub mod scenario;

#[cfg(feature = "asr")]
pub use asr::AsrHttp;
#[cfg(feature = "session")]
pub use ws_session::{SessionConfig, WsSession};
pub use fake::{FakeBody, FakeLlm};
// ⭐ 两份样例挂到 crate 根上（调用点就短一行：`brain_device::xiaoxiaobai()`）
pub use scenario::{microduck, microduck_persona, xiaoxiaobai, xiaoxiaobai_persona};
#[cfg(feature = "llm")]
pub use llm_http::{Config, LlmHttp};
#[cfg(feature = "notes")]
pub use notes::FileNotebook;
#[cfg(feature = "transport")]
pub use transport::{CurlTransport, Transport};
#[cfg(feature = "tts")]
pub use tts::TtsHttp;
