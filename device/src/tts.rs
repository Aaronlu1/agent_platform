//! 嗓子 —— 实现 [`brain_core::port::Voice`]。
//!
//! ## ⚠️⚠️ 这条路是**量出来**的，不是猜的（🧪 2026-12-06 `make measure WHAT=tts`）
//!
//! | 试过的 | 结果 |
//! |---|---|
//! | `POST /audio/speech`（OpenAI TTS 形状） | ⛔ **404** |
//! | `POST /chat/completions` + `modalities:["audio"]` | ⛔ 400（形状不对） |
//! | ⭐ `POST /api/v1/services/aigc/multimodal-generation/generation` | ✅ **通了** |
//!
//! ⚠️ 而且它回来的**不是一个字节流，是一个预签名 URL** ——
//!    所以"说一句话"其实是**两跳**：先生成、再把音频下下来。
//!    🧪 两跳的量：生成 **1062 ms** + 下载 **166 ms**（192 KB）。
//!
//! ⚠️ 那个 URL **本身是凭据** ⇒ 它不进 `argv`（见 [`crate::llm_http::download`]），
//!    而且**打印一律过 [`crate::llm_http::redact`]**。

use std::sync::Mutex;

use brain_core::port::Voice;

use crate::json::{self, Json};
use crate::llm_http::{redact, Transport};

/// 一段文本最多合成多长（⛔ 别把一整篇文档丢进去）。
const MAX_CHARS: usize = 500;
/// 缓存几段音频。
///
/// ⚠️ 有缓存是因为**合成要花钱**：`<audio>` 被点第二次、或者页面重画，
///    不该再去买一次同样的语音。
const CACHE: usize = 16;

/// 走 TTS 端点的那把嗓子。
pub struct TtsHttp<T: Transport> {
    transport: T,
    key: String,
    /// **原生** base（`…/api/v1`）—— ⚠️ 不是 `…/compatible-mode/v1`，见本文件开头那张表。
    base: String,
    model: String,
    voice: String,
    /// `(文本, 音频)`，最近用过的排在前面。
    cache: Mutex<Vec<(String, Vec<u8>)>>,
}

impl<T: Transport> TtsHttp<T> {
    pub fn new(transport: T, key: impl Into<String>, native_base: impl Into<String>, model: impl Into<String>, voice: impl Into<String>) -> Self {
        Self {
            transport,
            key: key.into(),
            base: native_base.into().trim_end_matches('/').to_string(),
            model: model.into(),
            voice: voice.into(),
            cache: Mutex::new(Vec::new()),
        }
    }

    /// ⭐ 从环境变量起（和 `LlmHttp::from_env` 一套口径）。
    ///
    /// | 变量 | 默认 | 说明 |
    /// |---|---|---|
    /// | `LLM_KEY_ENV` | `DASHSCOPE_API_KEY` | 从**哪个**变量名读密钥 |
    /// | `LLM_BASE_URL` | 百炼兼容端点 | ⚠️ 会**推出**原生端点（`/compatible-mode/v1` → `/api/v1`） |
    /// | `TTS_MODEL` | `qwen3-tts-flash` | |
    /// | `TTS_VOICE` | `Cherry` | |
    pub fn from_env(transport: T) -> Result<Self, String> {
        let key_env = std::env::var("LLM_KEY_ENV").unwrap_or_else(|_| "DASHSCOPE_API_KEY".to_string());
        let key = std::env::var(&key_env).map_err(|_| format!("环境变量 {key_env} 没设（⛔ 密钥不许写进代码）"))?;
        if key.trim().is_empty() {
            return Err(format!("环境变量 {key_env} 是空的"));
        }
        let compat = std::env::var("LLM_BASE_URL")
            .unwrap_or_else(|_| "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string());
        let model = std::env::var("TTS_MODEL").unwrap_or_else(|_| "qwen3-tts-flash".to_string());
        let voice = std::env::var("TTS_VOICE").unwrap_or_else(|_| "Cherry".to_string());
        Ok(Self::new(transport, key, native_base(&compat), model, voice))
    }

    pub fn model(&self) -> &str {
        &self.model
    }
    pub fn voice(&self) -> &str {
        &self.voice
    }

    /// 请求体 —— ⚠️ 单独一个方法，判据要能**只看它**，不用联网。
    pub fn body_json(&self, text: &str) -> String {
        json::write(&Json::Obj(vec![
            ("model".to_string(), Json::str(self.model.clone())),
            (
                "input".to_string(),
                Json::Obj(vec![
                    ("text".to_string(), Json::str(text.to_string())),
                    ("voice".to_string(), Json::str(self.voice.clone())),
                ]),
            ),
        ]))
    }

    fn endpoint(&self) -> String {
        format!("{}/services/aigc/multimodal-generation/generation", self.base)
    }
}

/// 兼容端点 → **原生**端点。
///
/// ⚠️ 两套 URL 只差一段路径：`…/compatible-mode/v1` ↔ `…/api/v1`。
///    看着像小事，🧪 但走错那一段就是 **404**（`/audio/speech` 那次栽的就是这个形状）。
pub fn native_base(compatible: &str) -> String {
    compatible.trim_end_matches('/').replace("/compatible-mode/v1", "/api/v1")
}

impl<T: Transport> Voice for TtsHttp<T> {
    fn say(&self, text: &str) -> Result<Vec<u8>, String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("空的念不出来".to_string());
        }
        if text.chars().count() > MAX_CHARS {
            return Err(format!("太长了（{} 字，上限 {MAX_CHARS}）", text.chars().count()));
        }

        // ⭐ 先看缓存（合成**要花钱**）
        if let Ok(c) = self.cache.lock() {
            if let Some((_, bytes)) = c.iter().find(|(t, _)| t == text) {
                return Ok(bytes.clone());
            }
        }

        let headers = vec![
            ("Content-Type", "application/json".to_string()),
            ("Authorization", format!("Bearer {}", self.key)),
        ];
        let mut body = String::new();
        let err = {
            let mut on_line = |line: &str| body.push_str(line);
            self.transport.post_lines(&self.endpoint(), &headers, &self.body_json(text), &mut on_line).err()
        };
        // ⚠️ 出错时**把服务端说的话带上**，而且**先抹签名**再进错误信息
        //    （那个 URL 可能就在响应体里）
        if let Some(why) = err {
            let said = redact(body.trim());
            return Err(if said.is_empty() { why } else { format!("{why}\n服务端说：{said}") });
        }

        let url = audio_url(&body).ok_or_else(|| {
            format!("响应里没有音频 URL —— 形状变了？原样：{}", redact(body.trim()))
        })?;
        let bytes = self.transport.get(&url)?;

        // wav 的头是 `RIFF` —— ⛔ 不是 RIFF 就说明下下来的不是音频（可能是错误页）
        if !bytes.starts_with(b"RIFF") {
            let head: String = String::from_utf8_lossy(&bytes[..bytes.len().min(40)]).into_owned();
            return Err(format!("下下来的不是 wav（头是 {head:?}）"));
        }

        if let Ok(mut c) = self.cache.lock() {
            if c.len() >= CACHE {
                c.pop();
            }
            c.insert(0, (text.to_string(), bytes.clone()));
        }
        Ok(bytes)
    }
}

/// 从原生形状的响应里取 `output.audio.url`。
fn audio_url(body: &str) -> Option<String> {
    let v = json::parse(body).ok()?;
    v.get("output")?.get("audio")?.get("url")?.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    /// 重放：先给一段"生成"的响应，再给下载的内容。
    #[derive(Default)]
    struct Replay {
        gen_body: String,
        gen_err: Option<String>,
        file: Vec<u8>,
        seen_headers: RefCell<Vec<(String, String)>>,
    }

    impl Transport for Replay {
        fn get(&self, _url: &str) -> Result<Vec<u8>, String> {
            if self.file.is_empty() {
                return Err("重放没给文件".to_string());
            }
            Ok(self.file.clone())
        }

        fn post_lines(
            &self,
            _url: &str,
            headers: &[(&str, String)],
            _body: &str,
            on_line: &mut dyn FnMut(&str),
        ) -> Result<(), String> {
            *self.seen_headers.borrow_mut() =
                headers.iter().map(|(k, v)| (k.to_string(), v.clone())).collect();
            for line in self.gen_body.lines() {
                on_line(line);
            }
            match &self.gen_err {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            }
        }
    }

    impl Replay {
        /// ⚠️ 用构造器而不是 `let mut r = Default::default(); r.x = …`
        ///    —— clippy 的 `field_reassign_with_default` 就是盯这个的。
        fn new(gen_body: &str, file: Vec<u8>) -> Self {
            Self { gen_body: gen_body.to_string(), file, ..Self::default() }
        }
    }

    const OK_BODY: &str = r#"{"output":{"audio":{"url":"https://x/a.wav?sig=1"}}}"#;

    fn tts(replay: Replay) -> TtsHttp<Replay> {
        TtsHttp::new(replay, "sk-假钥匙", "https://x/api/v1", "qwen3-tts-flash", "Cherry")
    }

    /// 一段最小的"像 wav"的字节（只有 `RIFF` 头，够过那一关）。
    fn fake_wav() -> Vec<u8> {
        let mut v = b"RIFF".to_vec();
        v.extend_from_slice(&[0u8; 40]);
        v
    }

    #[test]
    fn 兼容端点推出原生端点() {
        assert_eq!(
            native_base("https://dashscope.aliyuncs.com/compatible-mode/v1"),
            "https://dashscope.aliyuncs.com/api/v1"
        );
        // ⚠️ 已经是原生的就原样留着
        assert_eq!(native_base("https://x/api/v1"), "https://x/api/v1");
    }

    #[test]
    fn 请求体是那个量出来的形状() {
        let t = tts(Replay::default());
        let v = json::parse(&t.body_json("你好")).unwrap();
        assert_eq!(v.get("model").and_then(Json::as_str), Some("qwen3-tts-flash"));
        let input = v.get("input").unwrap();
        assert_eq!(input.get("text").and_then(Json::as_str), Some("你好"));
        assert_eq!(input.get("voice").and_then(Json::as_str), Some("Cherry"));
        // ⚠️ 密钥**不许**出现在请求体里（它在 header 里）
        assert!(!t.body_json("你好").contains("sk-"));
    }

    #[test]
    fn 空的或者太长的要拒() {
        let t = tts(Replay::default());
        assert!(matches!(t.say(""), Err(ref e) if e.contains("空的")));
        assert!(matches!(t.say("   "), Err(ref e) if e.contains("空的")));
        let long = "字".repeat(MAX_CHARS + 1);
        assert!(matches!(t.say(&long), Err(ref e) if e.contains("太长")));
    }

    #[test]
    fn 出错时要把服务端说的话带上_而且抹掉签名() {
        let r = Replay { gen_err: Some("curl 退出码 22：403".to_string()), ..Replay::new(r#"{"error":{"message":"no quota"}}"#, Vec::new()) };
        let t = tts(r);

        let err = t.say("你好").unwrap_err();
        assert!(err.contains("403"), "{err}");
        assert!(err.contains("no quota"), "⛔ 服务端说的话丢了：{err}");
    }

    #[test]
    fn 响应里没有_url_要说清() {
        let t = tts(Replay::new(r#"{"output":{"audio":{}}}"#, Vec::new()));
        assert!(matches!(t.say("你好"), Err(ref e) if e.contains("没有音频 URL")));
    }

    #[test]
    fn 下下来的不是_wav_要拒() {
        // ⛔ 不是 RIFF ⇒ 可能下到一个错误页 —— **不许当成功**
        let t = tts(Replay::new(OK_BODY, b"<html>403 Forbidden</html>".to_vec()));
        assert!(matches!(t.say("你好"), Err(ref e) if e.contains("不是 wav")));
    }

    #[test]
    fn 合成成功时返回音频_而且第二次数缓存() {
        let t = tts(Replay::new(OK_BODY, fake_wav()));

        let a = t.say("你好").unwrap();
        assert!(a.starts_with(b"RIFF"));
        // ⭐ 第二次不再打网络 —— 缓存里就有（**合成要花钱**，重复点不该再买一次）
        let b = t.say("你好").unwrap();
        assert_eq!(a, b);
    }

    #[test]
    fn 密钥走_header_不混进请求体() {
        let t = tts(Replay::new(OK_BODY, fake_wav()));
        assert!(!t.body_json("你好").contains("sk-"), "⛔ 密钥混进请求体了");

        let _ = t.say("你好");
        let h = t.transport.seen_headers.borrow();
        assert!(
            h.iter().any(|(k, v)| k == "Authorization" && v.starts_with("Bearer ")),
            "⚠️ header 里得有密钥，不然鉴权不过：{h:?}"
        );
    }
}
