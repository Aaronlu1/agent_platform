//! 耳朵 —— 实现 [`brain_core::port::Ear`]。
//!
//! ## ⚠️ 这条路是**量出来**的（🧪 2026-12-06 `make measure WHAT=asr`）
//!
//! | 试过的 | 结果 |
//! |---|---|
//! | ⭐ 原生端点 · `content:[{"audio": data-uri}]` | ✅ **通了**，转回原话 |
//! | `/chat/completions` · `content:[{type:"input_audio",…}]` | ⛔ 400（把 base64 当 URL 了） |
//! | 原生端点 · `input.audio` | ⛔ 400（要么 prompt 要么 messages） |
//!
//! ⇒ **和 TTS 用同一个原生端点**，只是 content 里放 `{"audio": …}`。
//!
//! ## ⭐ 那条测量是**闭环**的
//!
//! 它先用自己的嗓子说一句**已知的话**，再把那段（**自己拆开又包回去的**）wav 喂进来，
//! 看能不能**转回原话** —— 所以"通不通"不是看有没有报错，而是看**转回来对不对**。
//!
//! ## ⭐ 白捡两样
//!
//! 返回里带 `annotations: [{"language":"zh","emotion":"surprised"}]`
//! —— 模型**连情绪和语种都给了**。对机器人有用（照着情绪换表情）。
//! ⚠️ 但它们是**附赠**，⛔ 不一定有 ⇒ 按可选处理。

use brain_core::port::{Ear, Heard};

use crate::b64;
use crate::json::{self, Json};
use crate::transport::{redact, Transport};

/// 一段音频最长多少字节（⛔ 别把一整段录音全塞进 JSON）。
const MAX_AUDIO: usize = 8 * 1024 * 1024;

pub struct AsrHttp<T: Transport> {
    transport: T,
    key: String,
    /// **原生** base（`…/api/v1`）。
    base: String,
    model: String,
}

impl<T: Transport> AsrHttp<T> {
    pub fn new(transport: T, key: impl Into<String>, native_base: impl Into<String>, model: impl Into<String>) -> Self {
        Self {
            transport,
            key: key.into(),
            base: native_base.into().trim_end_matches('/').to_string(),
            model: model.into(),
        }
    }

    /// ⭐ 和 `LlmHttp` / `TtsHttp` 一套口径。
    ///
    /// | 变量 | 默认 |
    /// |---|---|
    /// | `LLM_KEY_ENV` | `DASHSCOPE_API_KEY` |
    /// | `LLM_BASE_URL` | 百炼兼容端点（会**推出**原生） |
    /// | `ASR_MODEL` | `qwen3-asr-flash` |
    pub fn from_env(transport: T) -> Result<Self, String> {
        let key_env = std::env::var("LLM_KEY_ENV").unwrap_or_else(|_| "DASHSCOPE_API_KEY".to_string());
        let key = std::env::var(&key_env).map_err(|_| format!("环境变量 {key_env} 没设（⛔ 密钥不许写进代码）"))?;
        if key.trim().is_empty() {
            return Err(format!("环境变量 {key_env} 是空的"));
        }
        let compat = std::env::var("LLM_BASE_URL")
            .unwrap_or_else(|_| "https://dashscope.aliyuncs.com/compatible-mode/v1".to_string());
        let model = std::env::var("ASR_MODEL").unwrap_or_else(|_| "qwen3-asr-flash".to_string());
        Ok(Self::new(transport, key, crate::transport::native_base(&compat), model))
    }

    pub fn model(&self) -> &str {
        &self.model
    }

    fn endpoint(&self) -> String {
        format!("{}/services/aigc/multimodal-generation/generation", self.base)
    }

    /// 请求体 —— ⚠️ 单独一个方法，判据要能**只看它**，不用联网。
    pub fn body_json(&self, wav: &[u8]) -> String {
        let uri = format!("data:audio/wav;base64,{}", b64::encode(wav));
        json::write(&Json::Obj(vec![
            ("model".to_string(), Json::str(self.model.clone())),
            (
                "input".to_string(),
                Json::Obj(vec![(
                    "messages".to_string(),
                    Json::Arr(vec![Json::Obj(vec![
                        ("role".to_string(), Json::str("user")),
                        (
                            "content".to_string(),
                            Json::Arr(vec![Json::Obj(vec![("audio".to_string(), Json::str(uri))])]),
                        ),
                    ])]),
                )]),
            ),
        ]))
    }
}

impl<T: Transport> Ear for AsrHttp<T> {
    fn hear(&self, wav: &[u8]) -> Result<Heard, String> {
        if wav.is_empty() {
            return Err("空的音频听不出东西".to_string());
        }
        if wav.len() > MAX_AUDIO {
            return Err(format!("音频太长（{} 字节，上限 {MAX_AUDIO}）", wav.len()));
        }
        // ⚠️ 先确认它是个 wav —— 不然后面收到一个莫名其妙的错
        //    （"转出来是乱的"和"模型不行"长得一样）
        crate::wav::parse(wav).map_err(|e| format!("这不是能听的 wav：{e}"))?;

        let headers = vec![
            ("Content-Type", "application/json".to_string()),
            ("Authorization", format!("Bearer {}", self.key)),
        ];
        let mut body = String::new();
        let err = {
            let mut on_line = |line: &str| body.push_str(line);
            self.transport.post_lines(&self.endpoint(), &headers, &self.body_json(wav), &mut on_line).err()
        };
        if let Some(why) = err {
            let said = redact(body.trim());
            return Err(if said.is_empty() { why } else { format!("{why}\n服务端说：{said}") });
        }

        parse_heard(&body)
            .ok_or_else(|| format!("响应里没找到识别结果 —— 形状变了？原样：{}", redact(&truncate(&body, 400))))
    }
}

/// 从原生形状的响应里取出识别结果。
///
/// 形状（🧪 量出来的）：
/// ```text
/// {"output":{"choices":[{"message":{"content":[{"text":"今天天气不错。"}],
///   "annotations":[{"language":"zh","emotion":"neutral"}]}}]}}
/// ```
fn parse_heard(body: &str) -> Option<Heard> {
    let v = json::parse(body).ok()?;
    let msg = v.get("output")?.get("choices")?.as_arr()?.first()?.get("message")?;

    // ⚠️ content 是**数组**（多模态那套），要把里面的 text 拼起来
    let text: String = msg
        .get("content")?
        .as_arr()?
        .iter()
        .filter_map(|c| c.get("text").and_then(Json::as_str))
        .collect::<Vec<_>>()
        .join("");
    if text.trim().is_empty() {
        return None;
    }

    // ⭐ 附赠：语种和情绪（⛔ 不一定有）
    let ann = msg.get("annotations").and_then(Json::as_arr).and_then(|a| a.first());
    let pick = |k: &str| ann.and_then(|a| a.get(k)).and_then(Json::as_str).map(str::to_string);

    Some(Heard { text: text.trim().to_string(), language: pick("language"), emotion: pick("emotion") })
}

fn truncate(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    #[derive(Default)]
    struct Replay {
        body: String,
        err: Option<String>,
        seen_body: RefCell<String>,
    }

    impl Transport for Replay {
        fn get(&self, _url: &str) -> Result<Vec<u8>, String> {
            Err("重放传输不下载".to_string())
        }
        fn post_lines(
            &self,
            _url: &str,
            _headers: &[(&str, String)],
            body: &str,
            on_line: &mut dyn FnMut(&str),
        ) -> Result<(), String> {
            *self.seen_body.borrow_mut() = body.to_string();
            for line in self.body.lines() {
                on_line(line);
            }
            match &self.err {
                Some(e) => Err(e.clone()),
                None => Ok(()),
            }
        }
    }

    fn asr(r: Replay) -> AsrHttp<Replay> {
        AsrHttp::new(r, "sk-假钥匙", "https://x/api/v1", "qwen3-asr-flash")
    }

    /// 一段最小的合法 wav。
    fn wav() -> Vec<u8> {
        crate::wav::from_pcm16(&[0i16; 16], 16000, 1)
    }

    const OK: &str = r#"{"output":{"choices":[{"finish_reason":"stop","message":{"annotations":[{"emotion":"surprised","language":"zh","type":"audio_info"}],"content":[{"text":"今天天气不错。"}],"role":"assistant"}}]}}"#;

    #[test]
    fn 认得出那句话() {
        let a = asr(Replay { body: OK.to_string(), ..Replay::default() });
        let h = a.hear(&wav()).unwrap();
        assert_eq!(h.text, "今天天气不错。");
    }

    #[test]
    fn 白捡的语种和情绪也要带出来() {
        // ⭐ 模型给了就收着 —— 机器人可以照着情绪换表情
        let a = asr(Replay { body: OK.to_string(), ..Replay::default() });
        let h = a.hear(&wav()).unwrap();
        assert_eq!(h.language.as_deref(), Some("zh"));
        assert_eq!(h.emotion.as_deref(), Some("surprised"));
    }

    #[test]
    fn 没有_annotations_也不该崩() {
        // ⚠️ 那两样是**附赠**，⛔ 不一定有 ⇒ 没有就是 None，不是错误
        let body = r#"{"output":{"choices":[{"message":{"content":[{"text":"嗯"}]}}]}}"#;
        let a = asr(Replay { body: body.to_string(), ..Replay::default() });
        let h = a.hear(&wav()).unwrap();
        assert_eq!(h.text, "嗯");
        assert_eq!(h.language, None);
        assert_eq!(h.emotion, None);
    }

    #[test]
    fn content_是多段时要拼起来() {
        let body = r#"{"output":{"choices":[{"message":{"content":[{"text":"今天"},{"text":"天气不错"}]}}]}}"#;
        let a = asr(Replay { body: body.to_string(), ..Replay::default() });
        assert_eq!(a.hear(&wav()).unwrap().text, "今天天气不错");
    }

    #[test]
    fn 请求体是那个量出来的形状() {
        let r = Replay::default();
        let a = asr(r);
        let v = json::parse(&a.body_json(&wav())).unwrap();
        assert_eq!(v.get("model").and_then(Json::as_str), Some("qwen3-asr-flash"));
        // ⚠️ 音频在 input.messages[0].content[0].audio，而且是 **data URI**
        let uri = v
            .get("input").unwrap()
            .get("messages").unwrap().as_arr().unwrap()[0]
            .get("content").unwrap().as_arr().unwrap()[0]
            .get("audio").unwrap().as_str().unwrap();
        assert!(uri.starts_with("data:audio/wav;base64,"), "实际：{}", &uri[..40.min(uri.len())]);
        // ⛔ 密钥不许混进请求体
        assert!(!a.body_json(&wav()).contains("sk-"));
    }

    #[test]
    fn 不是wav的要在本地就拒掉() {
        // ⚠️ 不先拦的话，报错会来自服务端，而且**看起来像模型的问题**
        let a = asr(Replay::default());
        let err = a.hear("这不是 wav".as_bytes()).unwrap_err();
        assert!(err.contains("不是能听的 wav"), "{err}");
    }

    #[test]
    fn 空的音频要拒() {
        let a = asr(Replay::default());
        assert!(matches!(a.hear(&[]), Err(ref e) if e.contains("空的")));
    }

    #[test]
    fn 出错时要把服务端说的话带上() {
        let r = Replay { body: r#"{"error":{"message":"no quota"}}"#.to_string(), err: Some("curl 退出码 22：403".to_string()), ..Replay::default() };
        let a = asr(r);
        let err = a.hear(&wav()).unwrap_err();
        assert!(err.contains("403") && err.contains("no quota"), "{err}");
    }

    #[test]
    fn 响应里没结果要说清() {
        let a = asr(Replay { body: r#"{"output":{}}"#.to_string(), ..Replay::default() });
        let err = a.hear(&wav()).unwrap_err();
        assert!(err.contains("没找到识别结果"), "{err}");
    }

    #[test]
    fn 识别出空串也算没结果() {
        let body = r#"{"output":{"choices":[{"message":{"content":[{"text":"   "}]}}]}}"#;
        let a = asr(Replay { body: body.to_string(), ..Replay::default() });
        assert!(a.hear(&wav()).is_err(), "空识别结果不该当一个正常的 Heard");
    }
}
