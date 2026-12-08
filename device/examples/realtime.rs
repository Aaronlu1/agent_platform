//! ⭐⭐ **「甲」那条会话的探实/演示** —— 用 `device::ws_session` 走一遍**闭环**。
//!
//! ## 它验的是什么（🧪 有"已知答案"的那种验法）
//!
//! ```text
//! TTS 念一句**已知的话**（24 kHz）→ 重采成 16 kHz → 灌进 realtime 会话
//!   → 它自带字幕（ASR 内置）把这句话转回来     ← ① 它听对了没有（有已知答案）
//!   → 它回一段音频（24 kHz）
//!   → ⭐ 再把那段音频用**现成的 ASR** 转回文字   ← ② ③ 闭环
//! ```
//!
//! ⭐ **不用麦克风、不用人说话** —— 输入的音频是我们自己合成的，所以"它对不对"能判。
//! ⚠️ 会花钱（一次会话 + 一次 TTS + 一次 ASR），所以 ⛔ 不在 `make check` 里。
//!
//! ## ⚠️ 协议那些事**不在这儿**（搬去 `device::ws_session` 了）
//!
//! 这个例子只做三件：**合成输入 · 灌进去 · 把事件收下来看**。
//! ⛔ 事件名、字段名（那个 `stash`）、采样率那些全在 [`brain_device::ws_session`] 里写着。
//!
//! 用法：`cargo run -p brain-device --example realtime`（要先 export 好密钥）

use std::io::Write;
use std::time::{Duration, Instant};

use brain_core::port::{Ear, Session, SessionEvent};
use brain_device::json::{self, Json};
use brain_device::transport::Transport;
use brain_device::wav;
use brain_device::{AsrHttp, CurlTransport, SessionConfig, WsSession};

/// ⚠️ 我们喂进去的**已知的话** —— ⛔ 改它就要改判据（它就是"已知答案"）
const HEARD_LINE: &str = "你好呀，请用一句话回答：今天天气怎么样？";

/// 灌进去的采样率（⭐ 16 kHz —— 🧪 实测：灌 24 kHz 它会听错）
const IN_RATE: u32 = 16_000;
/// 它出来的采样率（⭐ 24 kHz）
const OUT_RATE: u32 = 24_000;

fn main() {
    std::process::exit(match run() {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("⛔ {why}");
            2
        }
    });
}

fn run() -> Result<(), String> {
    let cfg = SessionConfig::from_env()?;
    println!("端点 {} · {}", cfg.host, cfg.path);
    println!("（密钥从环境变量读，⛔ 不打印）\n");

    // ── ① 合成"输入音频" ──
    println!("① 合成输入音频（TTS 念「{HEARD_LINE}」）");
    let pcm = synth_input(&cfg)?;
    println!("   {} 个样本（{:.1} s @ {IN_RATE} kHz）\n", pcm.len(), pcm.len() as f64 / IN_RATE as f64);

    // ── ② 开会话 ──
    println!("② 开会话（起隧道 + 握手 + 等 session.created）");
    let mut s = WsSession::open(&cfg)?;
    println!("   ✅ 开了\n");

    // ── ③ 灌音频（100 ms 一块；⭐ 末尾补静音）──
    let chunk = IN_RATE as usize / 10;
    println!("③ 灌音频（{} 块）", pcm.len().div_ceil(chunk));
    for c in pcm.chunks(chunk) {
        s.send_audio(c)?;
        std::thread::sleep(Duration::from_millis(40));
    }
    // ⭐⭐ **必须补静音** —— 服务端的 VAD 靠"静音 800 ms"才判"说完了"；
    //    🧪 不补的话它**一直等、什么都不回**（见 `ws_session` 的坑 1）
    let silence = vec![0i16; (IN_RATE as usize * 3) / 2];
    for c in silence.chunks(chunk) {
        s.send_audio(c)?;
    }
    println!("   ✅ 灌完了（末尾补了 1.5 s 静音）\n");

    // ── ④ 收事件（⭐ 平台只认四种；协议细节在实现里）──
    println!("④ 收事件（最多 25 秒）");
    let mut heard = String::new();
    let mut spoken = String::new();
    let mut audio: Vec<i16> = Vec::new();
    let deadline = Instant::now() + Duration::from_secs(25);
    while Instant::now() < deadline {
        match s.next_event(1200)? {
            Some(SessionEvent::Heard(t)) => {
                heard = t.clone();
                println!("   👂 它听成：{t}");
            }
            Some(SessionEvent::Spoken(t)) => {
                spoken = t.clone();
                println!("   🤖 它要说：{t}");
            }
            Some(SessionEvent::Audio(p)) => {
                audio.extend_from_slice(&p);
                if audio.len() < 2000 {
                    println!("   🔊 收到音频 +{} 样本（累计 {}）", p.len(), audio.len());
                }
            }
            Some(SessionEvent::Done) => {
                println!("   ⏹ 这一轮完了");
                break;
            }
            None => continue, // ⚠️ 这段时间没动静 —— **不是错**
        }
    }
    s.close()?;

    // ── ⑤ 闭环：拿收下来的音频跑一遍我们自己的 ASR ──
    println!("\n⑤ 闭环（把收下来的音频喂给我们自己的 ASR）");
    if audio.is_empty() {
        return Err("一段音频都没收到 ⇒ 这一步验不了".to_string());
    }
    let w = wav::from_pcm16(&audio, OUT_RATE, 1);
    let path = std::env::temp_dir().join("agp-realtime-out.wav");
    std::fs::write(&path, &w).map_err(|e| format!("写不了 {}：{e}", path.display()))?;
    println!("   {} 样本（{:.1} s）· 写成 {}", audio.len(), audio.len() as f64 / OUT_RATE as f64, path.display());

    let asr = AsrHttp::from_env(CurlTransport::default())?;
    let back = asr.hear(&w).map_err(|e| format!("ASR 没过：{e}"))?;
    let back = back.text.trim().to_string();

    println!("\n═══════════ 闭环 ═══════════");
    println!("   ① 我们喂的  ：{HEARD_LINE}");
    println!("      它听成  ：{}", if heard.is_empty() { "⚠️ 没收到字幕" } else { &heard });
    println!("   ② 它要说的  ：{}", if spoken.is_empty() { "⚠️ 没收到文字" } else { &spoken });
    println!("      音频转回  ：{}", if back.is_empty() { "⚠️ 空" } else { &back });
    println!("   ③ ②和音频转回的是不是同一件事 ⇒ ⚠️ **人工看一眼**（程序不替你判「像不像话」）");
    let _ = std::io::stdout().flush();
    Ok(())
}

/// 让 TTS 念那句已知的话，拿回来的 wav 重采成 16 kHz 裸 PCM。
fn synth_input(cfg: &SessionConfig) -> Result<Vec<i16>, String> {
    // ⚠️ 走**原生形状**那个端点（🧪 TTS 只认它，见 cmemory/03）
    let native = format!("https://{}/api/v1", cfg.host);
    let url = format!("{native}/services/aigc/multimodal-generation/generation");
    let body = json::write(&Json::obj(vec![
        ("model", Json::str("qwen3-tts-flash")),
        ("input", Json::obj(vec![("text", Json::str(HEARD_LINE)), ("voice", Json::str("Cherry"))])),
    ]));
    let t = CurlTransport::default();
    let headers =
        vec![("Content-Type", "application/json".to_string()), ("Authorization", format!("Bearer {}", cfg.key))];
    let mut out = String::new();
    t.post_lines(&url, &headers, &body, &mut |l| out.push_str(l)).map_err(|e| format!("TTS 没通：{e}"))?;
    let v = json::parse(&out).map_err(|e| format!("TTS 响应不是 JSON：{e}"))?;
    let audio_url = v
        .get("output")
        .and_then(|o| o.get("audio"))
        .and_then(|a| a.get("url"))
        .and_then(|u| u.as_str())
        .ok_or_else(|| format!("TTS 没给音频 URL（回的是：{}）", out.chars().take(160).collect::<String>()))?;
    let bytes = t.get(audio_url).map_err(|e| format!("下载 TTS 音频失败：{e}"))?;
    let (samples, rate, _ch) = wav::pcm16(&bytes)?;
    if rate != IN_RATE {
        println!("   （TTS 回来 {rate} Hz ⇒ 重采成 {IN_RATE} Hz）");
    }
    Ok(resample(&samples, rate, IN_RATE))
}

/// 线性重采（⚠️ 不是丢样本 —— 那会混叠，字幕会变差）
fn resample(from: &[i16], from_rate: u32, to_rate: u32) -> Vec<i16> {
    if from_rate == to_rate {
        return from.to_vec();
    }
    let ratio = f64::from(from_rate) / f64::from(to_rate);
    let out_len = ((from.len() as f64) / ratio) as usize;
    let mut out = Vec::with_capacity(out_len);
    for i in 0..out_len {
        let pos = i as f64 * ratio;
        let a = pos.floor() as usize;
        let frac = pos - a as f64;
        let s0 = from.get(a).copied().unwrap_or(0);
        let s1 = from.get(a + 1).copied().unwrap_or(s0);
        let v = f64::from(s0) + (f64::from(s1) - f64::from(s0)) * frac;
        out.push(v.round() as i16);
    }
    out
}
