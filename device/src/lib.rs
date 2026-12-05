//! # brain-device —— `core` 那两个接口的**实现**
//!
//! | 模块 | 实现 | 是什么 |
//! |---|---|---|
//! | [`fake`] | [`brain_core::port::Llm`] + [`brain_core::port::Body`] | ⭐ 假大脑 / 假躯体 —— 让整条链路**脱机可测** |
//!
//! ⚠️ 真实现（LLM 客户端、小脑控制面）还没写 —— 见本目录的 `README.md`。
//!
//! ⛔ 这一层会出现 core 里**不许**出现的东西：JSON · HTTP · TLS · API Key · 串口。
//!    它们全是"外部世界的事实"，属于实现。

pub mod fake;

pub use fake::{FakeBody, FakeLlm};
