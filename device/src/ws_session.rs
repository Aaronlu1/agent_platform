//! ⭐⭐ **realtime 会话**（`Session` 的实现）—— 只管**协议**和**管子**，⛔ 不管业务。
//!
//! # 它是什么
//!
//! 连千问那条 **realtime** 语音端点，把 [`brain_core::port::Session`] 那个接口落到实处：
//! **灌音频 · 收事件 · 关掉**。实现方式 = `openssl s_client` 当 TLS 隧道
//! （Rust 的 `std` 没有 TLS，而 crates.io 拉不动 —— 见 `cmemory/01`）+ [`crate::ws`] 的帧编解码。
//!
//! # ⭐⭐ 协议真相（🧪 2026-12-08 真跑出来的，⛔ 不是我猜的）
//!
//! 那条连接上一共 **16 种**事件。**这里**收它们，**`core` 那边**只认四种语义事件：
//!
//! | 它发来的（**原样**） | 我们翻成 |
//! |---|---|
//! | `conversation.item.input_audio_transcription.delta`（字段叫 **`stash`**！） | [`SessionEvent::Heard`] |
//! | `conversation.item.input_audio_transcription.completed` | [`SessionEvent::Heard`]（整句） |
//! | `response.audio_transcript.done` | [`SessionEvent::Spoken`] |
//! | `response.audio.delta`（base64 PCM） | [`SessionEvent::Audio`] |
//! | `response.done` | [`SessionEvent::Done`] |
//! | 其余十来种（`committed` / `content_part.*` …） | ⛔ **丢掉**（平台不认识，也不该认识） |
//! | `speech_started` · `response.created` | ⛔ 也**不翻出去** —— ⭐ 但它俩一响就把「这一轮完了」那道闩**松开**（见坑 4） |
//!
//! ## ⚠️ 四个**踩过的坑**（写在这儿，免得下次重踩）
//!
//! 1. ⭐ **喂完必须补一段静音**：服务端的 VAD 靠「**静音 800 ms**」判"说完了"
//!    （`silence_duration_ms: 800`）。🧪 喂完就停手 ⇒ 它**一直等、什么都不回**。
//! 2. ⚠️ **音色不能套 TTS 那套名字**：🧪 设 `voice:"Cherry"` ⇒
//!    `Voice 'Cherry' is not supported`（realtime 默认 `Tina`，它有自己的音色表）。
//! 3. ⚠️ **字幕字段叫 `stash`，而且它分两段语义**：讲话中 `text` 是空、`stash` 是**累计**；
//!    commit 之后 `text` 变**累计**、`stash` 变**增量** ⇒ 拿"**非空优先**"读它。
//! 4. ⭐⭐ **一条会话是"连着聊"的，⛔ 不是只服务一轮** —— 当年的实现把"这一轮完了"记成一个
//!    **一去不回的闩**（`done`）⇒ 🧪 第二轮说了话，它**一点反应都没有**（⚠️ 症状是"什么都没发生"，
//!    最难查的那种）。⭐ 修法：`speech_started` / `response.created` 一响就**把闩松开**（见 `map_event`），
//!    而且**一轮完了之后那些尾巴事件不许挡住新一轮**（见 `next_event`）。
//! 5. ⭐⭐ **`wait_ms=0`（"只收已经来的"）那一次也得去挪通道** —— ⛔ 别只在"等到了"那一路挪。
//!    ⚠️ 当年的 `pump` 就是这样 ⇒ 🧪 网页那个节奏（每 ~100 ms 来收一次、`wait_ms=0`）下
//!    **一个字都收不到**（判据看着"没报错"，其实是空的）。
//!    ⚠️ 而且**脱机判据抓不到它**：假会话不理会 `wait_ms` ⇒ ⭐ 这种错只能被真机逼出来。
//!
//! ## ⭐ 采样率（⚠️ 这是**这条连接**的规矩，⛔ 不是平台的）
//!
//! | | 值 | 怎么知道的 |
//! |---|---|---|
//! | 灌进去 | ⭐ **16 kHz** | 🧪 灌 16 kHz 它**听对**了（听错的话字幕会是乱的） |
//! | 出来的 | ⭐ **24 kHz** | 🧪 105600 样本 ≈ 4.4 s ⇒ 24 kHz |
//!
//! ⛔ **别改这里就以为平台改了** —— 想换规矩就换个 [`Session`] 实现。

use std::io::{Read, Write};
use std::process::{Command, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use brain_core::port::{Session, SessionEvent};
use brain_core::ws::{Decoder, Frame, encode_client, handshake_request, nonce, verify_accept};

use crate::b64;
use crate::json::{self, Json};

/// 连上之前要知道的几件事（⚠️ 都从环境变量来，⛔ 不写死）。
#[derive(Debug, Clone)]
pub struct SessionConfig {
    /// 端点主机（从 base_url 里推出来）
    pub host: String,
    /// 那条 realtime 的路径
    pub path: String,
    /// 密钥 —— ⚠️ **只进握手请求体、⛔ 不进 argv**（同 `llm_http` 那条纪律）
    pub key: String,
}

impl SessionConfig {
    /// 从环境变量拼一份（`LLM_BASE_URL` / `WS_MODEL` / 密钥那几个，和别的实现同一套）。
    pub fn from_env() -> Result<Self, String> {
        let key_env = std::env::var("LLM_KEY_ENV").unwrap_or_else(|_| "DASHSCOPE_API_KEY".to_string());
        let key = std::env::var(&key_env).map_err(|_| format!("环境变量 {key_env} 没设（⛔ 密钥不许写进代码）"))?;
        if key.trim().is_empty() {
            return Err(format!("环境变量 {key_env} 是空的"));
        }
        let base = std::env::var("LLM_BASE_URL")
            .unwrap_or_else(|_| "https://maas.qianwenaiapi.com/compatible-mode/v1".to_string());
        let host = base
            .trim_start_matches("https://")
            .trim_start_matches("http://")
            .split('/')
            .next()
            .unwrap_or("")
            .to_string();
        if host.is_empty() {
            return Err("从 LLM_BASE_URL 里推不出 host".to_string());
        }
        let model = std::env::var("WS_MODEL").unwrap_or_else(|_| "qwen3.8-omni-flash-realtime".to_string());
        Ok(Self { host, path: format!("/api-ws/v1/realtime?model={model}"), key })
    }
}

/// ⭐ 一条开着的 realtime 会话。
pub struct WsSession {
    child: std::process::Child,
    rx: mpsc::Receiver<Vec<u8>>,
    /// 还没解成帧的字节
    buf: Vec<u8>,
    dec: Decoder,
    /// ⭐ 上一段"它听成"的**累计**文本（协议那边是逐段涨的）
    heard: String,
    /// 已经"说过 Done"了 —— 后面再来事件就不当数（⚠️ 免得同一条被当两轮）
    done: bool,
}

impl WsSession {
    /// 起隧道 + 握手 + **等到 `session.created`**（那才算真的开了）。
    pub fn open(cfg: &SessionConfig) -> Result<Self, String> {
        let mut child = Command::new("openssl")
            .args([
                "s_client",
                "-connect",
                &format!("{}:443", cfg.host),
                "-servername",
                &cfg.host,
                // ⚠️ `-quiet`：不打会话信息（那会污染 stdout 上我们真正要读的字节）
                "-quiet",
                // ⚠️ stdin 关了也继续读（我们写完就不关，等着收）
                "-ign_eof",
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // ⚠️ stderr **丢掉**（⛔ 不能 piped 又不读 —— 塞满了会把子进程卡死）
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| format!("起不了 openssl：{e}"))?;

        let (tx, rx) = mpsc::channel::<Vec<u8>>();
        let mut stdout = child.stdout.take().ok_or("拿不到 stdout 管道")?;
        std::thread::spawn(move || {
            let mut chunk = [0u8; 4096];
            loop {
                match stdout.read(&mut chunk) {
                    Ok(0) => break,
                    Ok(n) => {
                        if tx.send(chunk[..n].to_vec()).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        });

        let mut me = Self { child, rx, buf: Vec::new(), dec: Decoder::new(), heard: String::new(), done: false };

        // ── 握手 ──
        // ⭐ nonce 由**本层**给（core 只做算术，⛔ 不碰设备）；⚠️ 鉴权头也**在这儿**加
        //    （core 里连它的名字都不许有 —— A 判据）
        let k = b64::encode(&urandom16());
        let req = handshake_request(&cfg.host, &cfg.path, &k, &[("Authorization", &format!("Bearer {}", cfg.key))]);
        me.child
            .stdin
            .as_mut()
            .ok_or("拿不到 stdin 管道")?
            .write_all(req.as_bytes())
            .map_err(|e| format!("握手写不进去：{e}"))?;

        // 读握手响应（等到那个空行）
        let head = loop {
            if let Some(p) = me.buf.windows(4).position(|w| w == b"\r\n\r\n") {
                let h = me.buf[..p].to_vec();
                me.buf.drain(..p + 4);
                break h;
            }
            if !me.pump(1500) {
                return Err(format!("1.5 s 内没收到完整握手响应（收到 {} 字节）", me.buf.len()));
            }
        };
        let hs = String::from_utf8_lossy(&head).to_string();
        let status = hs.lines().next().unwrap_or("").to_string();
        if !status.contains("101") {
            // ⚠️ 把服务端原话带上（401 是 key、403 是没额度/没开通、404 是路径）
            return Err(format!("握手不是 101 ⇒ {hs}"));
        }
        let accept = hs
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("sec-websocket-accept"))
            .and_then(|l| l.split_once(':'))
            .map(|(_, v)| v.trim().to_string())
            .unwrap_or_default();
        if !verify_accept(&k, &accept) {
            return Err(format!("Sec-WebSocket-Accept 对不上（收到 {accept:?}）"));
        }

        // ── 等到 `session.created`（那才算开好了）──
        loop {
            match me.next_raw_text(3000)? {
                Some(t) => {
                    if event_type(&t).as_deref() == Some("session.created") {
                        return Ok(me);
                    }
                    // ⚠️ 还没 created 就先来别的（少见）：接着等，⛔ 不当错
                }
                None => return Err("3 s 内没等到 session.created".to_string()),
            }
        }
    }

    /// 发一条 JSON 事件（⭐ 客户端发的帧**必须带掩码** —— `encode_client` 管这个）
    fn send(&mut self, body: &str) -> Result<(), String> {
        let wire = encode_client(&Frame::Text(body.to_string()), nonce([1, 2, 3, 4]));
        self.child.stdin.as_mut().ok_or("stdin 没了")?.write_all(&wire).map_err(|e| format!("写帧失败：{e}"))
    }

    /// 等到一个**文本帧**（`Ok(None)` = 这段时间里没来东西）
    fn next_raw_text(&mut self, ms: u64) -> Result<Option<String>, String> {
        let deadline = Instant::now() + Duration::from_millis(ms);
        loop {
            match self.dec.decode(&mut self.buf) {
                Ok(Some(Frame::Text(s))) => return Ok(Some(s)),
                Ok(Some(Frame::Ping(p))) => {
                    // ⚠️ RFC：收到 Ping **必须**回 Pong（不回会被对面的心跳掐掉）
                    let wire = encode_client(&Frame::Pong(p), nonce([9, 9, 9, 9]));
                    let _ = self.child.stdin.as_mut().ok_or("stdin 没了")?.write_all(&wire);
                }
                Ok(Some(Frame::Close(c, r))) => return Err(format!("对面关了：{c} {r}")),
                Ok(Some(_)) => continue, // 二进制等：这条协议用不上
                Ok(None) => {
                    // ⭐ **先挪一次**（不等）—— 通道里**可能已经有东西了**。
                    //    ⚠️⛔ 这一步不能省：`ms=0`（"只收已经来的"）那次要是只靠"等到了才挪"，
                    //    会**永远看不见**已经到了的字节（🧪 真机逼出来的，见模块文档坑 5）。
                    let got = self.pump(if Instant::now() >= deadline { 0 } else { 100 });
                    if !got && Instant::now() >= deadline {
                        return Ok(None);
                    }
                }
                Err(e) => return Err(format!("协议错：{e:?}")),
            }
        }
    }

    /// 尽量收一点进来；`false` = 这段时间里一个字节都没有
    ///
    /// ⚠️ **`ms=0` 也要把"已经躺在通道里"的挪出来** —— ⛔ 别只在"等到了"那一路挪：
    ///    收的那一方（`next_event(0)`，网页那个节奏）就是靠这一下才看得见东西的。
    fn pump(&mut self, ms: u64) -> bool {
        let mut got = false;
        if let Ok(chunk) = self.rx.recv_timeout(Duration::from_millis(ms)) {
            self.buf.extend_from_slice(&chunk);
            got = true;
        }
        while let Ok(c) = self.rx.try_recv() {
            self.buf.extend_from_slice(&c);
            got = true;
        }
        got
    }
}

impl Session for WsSession {
    fn send_audio(&mut self, pcm: &[i16]) -> Result<(), String> {
        // ⭐ 协议上就是"往输入缓冲里追加" —— 我们 ⛔ 不判句、⛔ 不 commit（那是服务端 VAD 的事）
        let body = json::write(&Json::obj(vec![
            ("type", Json::str("input_audio_buffer.append")),
            ("audio", Json::str(b64::encode(&le_bytes(pcm)))),
        ]));
        self.send(&body)
    }

    fn next_event(&mut self, wait_ms: u64) -> Result<Option<SessionEvent>, String> {
        // ⭐⭐ 一轮完了以后，**这一轮的尾巴不再往外发**（免得同一条被当成两轮）——
        //    ⚠️ 但⛔ **不能就此对后面的事不闻不问**：新一轮开始时 `map_event` 会把闩松开，
        //    所以要**接着读**（把尾巴读完，才有机会碰到 `speech_started` / `response.created`）。
        //    🧪 老实现是"`done` 就直接 `return Ok(None)`" ⇒ 第二轮**永远出不来**（见模块文档坑 4）。
        let deadline = Instant::now() + Duration::from_millis(wait_ms);
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            let Some(text) = self.next_raw_text(left.as_millis() as u64)? else {
                return Ok(None); // ⚠️ 这段时间里什么都没来 —— **不是错**
            };
            if let Some(ev) = map_event(&text, &mut self.heard, &mut self.done) {
                return Ok(Some(ev));
            }
            if Instant::now() >= deadline {
                return Ok(None);
            }
        }
    }

    fn close(&mut self) -> Result<(), String> {
        // ⚠️ 收尾要做干净：⛔ 不留僵尸（🧪 实测 kill + wait 是 0 ms）
        let _ = self.child.kill();
        let _ = self.child.wait();
        Ok(())
    }
}

impl Drop for WsSession {
    fn drop(&mut self) {
        // ⛔ 忘了 close 也不许留子进程
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

// ─────────────────── 协议事件 → 平台事件（⭐ 这一层就是"翻译"）───────────────────

/// ⭐ **这条连接的十几种事件，只翻四种出去**（⛔ 其余丢掉 —— 平台不认识也不该认识）。
///
/// ⚠️ 它被**拆出来**是为了能**脱机单测**：喂一段**录下来的真事件**，看翻出来对不对
///    （同 `llm_http` 那套"重放录制的 SSE" —— ⛔ 不联网、不用密钥）。
fn map_event(text: &str, heard: &mut String, done: &mut bool) -> Option<SessionEvent> {
    let v = json::parse(text).ok()?;
    let ty = v.get("type").and_then(Json::as_str)?;
    match ty {
        // ⭐⭐ **新一轮开始** ⇒ 把"这一轮完了"那道闩**松开**（一条会话是连着聊的，⛔ 不是只服务一轮）。
        //    ⚠️ 两条都认（谁先到算谁）：`speech_started`（用户开口了）· `response.created`（它开始答了）。
        //    ⭐ 顺带把上一轮的字幕累计**清掉** —— ⛔ 不清的话，新一轮的头几个字会拿去跟上一轮的整句比，
        //      "没涨就不发"那条判断会变得没有意义（可能把新一轮的开头吞掉）。
        //    ⛔ 这两条**本身不翻出去**（平台不认识它们，也不该认识）。
        "input_audio_buffer.speech_started" | "response.created" => {
            *done = false;
            heard.clear();
            None
        }
        // ① 它**听到**的字（⚠️ 字段叫 `stash`！而且"非空优先"读 —— 见本文件开头的坑 3）
        "conversation.item.input_audio_transcription.delta" => {
            let now = nonempty(v.get("text").and_then(Json::as_str))
                .or_else(|| nonempty(v.get("stash").and_then(Json::as_str)))?;
            if now == heard {
                return None; // 没涨就不重复发
            }
            *heard = now.to_string();
            Some(SessionEvent::Heard(now.to_string()))
        }
        // ⚠️ `.completed` 带的是整句（`transcript`）—— 它**替换**掉累计那一条
        "conversation.item.input_audio_transcription.completed" => {
            let all = nonempty(v.get("transcript").and_then(Json::as_str))?;
            if all == heard {
                return None;
            }
            *heard = all.to_string();
            Some(SessionEvent::Heard(all.to_string()))
        }
        // ② 它**要说**的字 —— ⭐ 用 `.done` 那条（带的是整句 `transcript`）
        "response.audio_transcript.done" => {
            let all = nonempty(v.get("transcript").and_then(Json::as_str))?;
            Some(SessionEvent::Spoken(all.to_string()))
        }
        // ③ 它出来的**音频**（base64 → 裸 PCM 16-bit，⚠️ 24 kHz）
        "response.audio.delta" => {
            let b = v.get("delta").and_then(Json::as_str)?;
            let bytes = b64::decode(b).ok()?;
            // ⚠️ 用 `as_chunks`（clippy 那条 `chunks_exact_to_as_chunks` 钉着它）
            Some(SessionEvent::Audio(bytes.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect()))
        }
        // ④ 这一轮完了
        //    ⚠️ `response.done` 是**整轮**完（`response.audio.done` 只是音频完）—— 认这个
        "response.done" => {
            *done = true;
            Some(SessionEvent::Done)
        }
        _ => None, // ⭐ 其余：丢掉（`speech_started` / `committed` / `content_part.*` …）
    }
}

fn event_type(text: &str) -> Option<String> {
    json::parse(text).ok()?.get("type").and_then(Json::as_str).map(str::to_string)
}

fn nonempty(s: Option<&str>) -> Option<&str> {
    s.filter(|x| !x.is_empty())
}

fn le_bytes(pcm: &[i16]) -> Vec<u8> {
    pcm.iter().flat_map(|x| x.to_le_bytes()).collect()
}

/// 16 字节随机 —— ⚠️ **踩过坑**：`std::fs::read("/dev/urandom")` 会**读到 EOF**，
/// 而它**永远不 EOF** ⇒ 整个程序挂死。⭐ 必须"开文件 + `read_exact`"。
fn urandom16() -> [u8; 16] {
    let mut b = [0u8; 16];
    let ok = std::fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(&mut b)).is_ok();
    if !ok {
        // 读不到就拿时间兜底（⚠️ 用途只是"每次不一样"，⛔ 不是密码学）
        let n = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        b[..8].copy_from_slice(&n.to_le_bytes());
        b[8..].copy_from_slice(&n.rotate_left(29).to_le_bytes());
    }
    b
}

#[cfg(test)]
mod tests {
    use super::*;

    /// ⭐⭐ **重放真事件**（🧪 2026-12-08 那条连接上原样录下来的）—— ⛔ 不联网、不用密钥。
    ///
    /// ⚠️ 判据要钉的是**翻译**对不对（哪几种留下、字段读哪个、丢掉哪些），
    ///    ⛔ 不是"JSON 长得像不像"。
    #[test]
    fn 真事件_翻出来的东西对() {
        let mut heard = String::new();
        let mut done = false;

        // ① 讲话中：`text` 是空、`stash` 是**累计** ⇒ 要读 stash
        let e = r#"{"type":"conversation.item.input_audio_transcription.delta","item_id":"i1","content_index":0,"text":"","stash":"你好呀，请用","language":"zh","emotion":"neutral"}"#;
        assert_eq!(map_event(e, &mut heard, &mut done), Some(SessionEvent::Heard("你好呀，请用".into())));

        // ② commit 之后：`text` 变**累计**、`stash` 变**增量** ⇒ 要读 text（⭐ "非空优先"）
        let e2 = r#"{"type":"conversation.item.input_audio_transcription.delta","item_id":"i1","content_index":0,"text":"你好呀，请用一句话回答","stash":"。今天天气怎么样。","language":"zh","emotion":"happy"}"#;
        assert_eq!(map_event(e2, &mut heard, &mut done), Some(SessionEvent::Heard("你好呀，请用一句话回答".into())));

        // ③ 整句那条：`transcript`
        let e3 = r#"{"type":"conversation.item.input_audio_transcription.completed","item_id":"i1","transcript":"你好呀，请用一句话回答。今天天气怎么样。"}"#;
        assert_eq!(
            map_event(e3, &mut heard, &mut done),
            Some(SessionEvent::Heard("你好呀，请用一句话回答。今天天气怎么样。".into()))
        );

        // ④ 它要说的话（整句）
        let e4 = r#"{"type":"response.audio_transcript.done","transcript":"我没法实时看到你那边的天气，所以给不出准确答案。"}"#;
        assert_eq!(
            map_event(e4, &mut heard, &mut done),
            Some(SessionEvent::Spoken("我没法实时看到你那边的天气，所以给不出准确答案。".into()))
        );

        // ⑤ 音频那一块：base64 → i16（⚠️ 4 个字节 ⇒ 2 个样本）
        let e5 = r#"{"type":"response.audio.delta","delta":"AQACAA"}"#;
        assert_eq!(map_event(e5, &mut heard, &mut done), Some(SessionEvent::Audio(vec![1, 2])));

        // ⑥ 这一轮完了
        let e6 = r#"{"type":"response.done","response":{"id":"resp_x","status":"completed"}}"#;
        assert_eq!(map_event(e6, &mut heard, &mut done), Some(SessionEvent::Done));
        assert!(done, "Done 之后要记住");
    }

    #[test]
    fn 平台不认识的十来种_一律丢掉() {
        let mut heard = String::new();
        let mut done = false;
        // 🧪 这些是真连接上出现过、而**平台不该认识**的
        for e in [
            r#"{"type":"input_audio_buffer.speech_started","audio_start_ms":0}"#,
            r#"{"type":"input_audio_buffer.speech_stopped","audio_end_ms":4160}"#,
            r#"{"type":"input_audio_buffer.committed","item_id":"i1"}"#,
            r#"{"type":"conversation.item.created","item":{"id":"i1"}}"#,
            r#"{"type":"response.created","response":{"id":"resp_x"}}"#,
            r#"{"type":"response.output_item.added","output_index":0}"#,
            r#"{"type":"response.content_part.added"}"#,
            r#"{"type":"response.audio_transcript.delta","delta":"我没法"}"#,
            r#"{"type":"response.audio.done"}"#,
            r#"{"type":"response.content_part.done"}"#,
            r#"{"type":"response.output_item.done"}"#,
            r#"{"type":"session.updated","session":{"id":"sess_x"}}"#,
        ] {
            assert_eq!(map_event(e, &mut heard, &mut done), None, "⛔ 这种不该翻出去：{e}");
        }
        assert!(!done, "⛔ 别把 `response.audio.done` 当整轮完（那是音频完，不是整轮完）");
    }

    #[test]
    fn 坏输入不许当没事() {
        let mut heard = String::new();
        let mut done = false;
        // ⛔ 不是 JSON / 没有 type / 该有的字段没有 ⇒ 一律 None（**丢掉**，⛔ 不许编一个出来）
        assert_eq!(map_event("这不是 JSON", &mut heard, &mut done), None);
        assert_eq!(map_event(r#"{"no_type":1}"#, &mut heard, &mut done), None);
        assert_eq!(
            map_event(r#"{"type":"response.audio.delta"}"#, &mut heard, &mut done),
            None,
            "⛔ 音频事件没有 delta 字段：不许编一段空的出来"
        );
    }

    #[test]
    fn 同一个累计_不重复发() {
        let mut heard = String::new();
        let mut done = false;
        let e = r#"{"type":"conversation.item.input_audio_transcription.delta","text":"","stash":"你好"}"#;
        assert!(map_event(e, &mut heard, &mut done).is_some(), "第一次该出");
        assert_eq!(map_event(e, &mut heard, &mut done), None, "⛔ 没涨就不该再发一条");
    }

    /// ⭐⭐ **一条会话连着聊两轮** —— 这条钉的就是"当年的病根"（闩一去不回）。
    ///
    /// ⚠️ 判据是**第二轮出得来**（不是"第一轮对" —— 那个上面那条已经钉着了）。
    #[test]
    fn 一条会话_第二轮要出得来() {
        let mut heard = String::new();
        let mut done = false;

        // ── 第一轮 ──
        let t1 = r#"{"type":"conversation.item.input_audio_transcription.completed","transcript":"第一句"}"#;
        assert_eq!(map_event(t1, &mut heard, &mut done), Some(SessionEvent::Heard("第一句".into())));
        assert_eq!(
            map_event(r#"{"type":"response.done","response":{"status":"completed"}}"#, &mut heard, &mut done),
            Some(SessionEvent::Done)
        );
        assert!(done, "第一轮该完");

        // ── 第二轮：⭐ 用户又开口了 ⇒ 闩必须松开 ──
        let start = r#"{"type":"input_audio_buffer.speech_started","audio_start_ms":0}"#;
        assert_eq!(map_event(start, &mut heard, &mut done), None, "⛔ 这条本身不该翻出去");
        assert!(!done, "⛔ 第二轮开始时闩没松开 —— 那第二轮就什么都出不来（这就是当年的病根）");
        assert!(heard.is_empty(), "⛔ 上一轮的字幕要清掉，不然新一轮的头几个字会比出假的「没涨」");

        let t2 = r#"{"type":"conversation.item.input_audio_transcription.completed","transcript":"第二句"}"#;
        assert_eq!(map_event(t2, &mut heard, &mut done), Some(SessionEvent::Heard("第二句".into())), "⭐ 第二轮的字幕要出得来");
        assert_eq!(
            map_event(r#"{"type":"response.done","response":{"status":"completed"}}"#, &mut heard, &mut done),
            Some(SessionEvent::Done),
            "⭐ 第二轮的结尾也要出得来"
        );
    }

    /// ⭐ `response.created`（它开始答了）**同样**算新一轮 —— ⚠️ 有些时候用户先不出声（比如我们灌的是合成音）。
    #[test]
    fn 它开始答了也算新一轮_闩一样松开() {
        let mut heard = String::from("上一轮那句");
        let mut done = true;
        assert_eq!(map_event(r#"{"type":"response.created","response":{"id":"resp_2"}}"#, &mut heard, &mut done), None);
        assert!(!done, "⛔ 它开始答了就是新一轮，闩得松开");
        assert!(heard.is_empty(), "上一轮的字幕要清掉");
    }

    #[test]
    fn 掩码键_每次不一样_而且撞不了() {
        // ⚠️ 这条只是钉住"它不常量、不 panic"
        let a = nonce([1, 2, 3, 4]);
        let b = nonce([5, 6, 7, 8]);
        assert_ne!(a, b);
        assert_ne!(urandom16(), urandom16(), "⭐ 两次取出来应该不一样");
    }
}
