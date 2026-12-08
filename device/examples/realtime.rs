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
//! ⚠️ 会花钱（一条会话 + 每轮一次 TTS + 结尾一次 ASR），所以 ⛔ 不在 `make check` 里。
//!
//! ## ⭐⭐ `-- [轮数]`：**一条会话连着聊几轮**（⚠️ 这条比"第一轮"值钱）
//!
//! 一条会话是**开着**的，⛔ 不是"一问一答就开一条新的" —— 所以第二轮灌进去之后**还得有反应**。
//! ⚠️ 反面教材：当年的实现一轮 `Done` 之后就把管子封死 ⇒ 第二轮**毫无反应**
//!    （症状是纯"什么都没发生"，最难查）。⭐ 判据就在这儿：**第二轮的 `Heard`/`Spoken` 出得来**。
//!
//! ## ⚠️ 协议那些事**不在这儿**（搬去 `device::ws_session` 了）
//!
//! 这个例子只做三件：**合成输入 · 灌进去 · 把事件收下来看**。
//! ⛔ 事件名、字段名（那个 `stash`）、采样率那些全在 [`brain_device::ws_session`] 里写着。
//!
//! 用法：`cargo run -p brain-device --example realtime -- [轮数]`（要先 export 好密钥）

use std::io::Write;
use std::time::{Duration, Instant};

use brain_core::port::{Ear, Session, SessionEvent};
use brain_device::json::{self, Json};
use brain_device::transport::Transport;
use brain_device::wav;
use brain_device::{AsrHttp, CurlTransport, SessionConfig, WsSession};

/// ⚠️ 每一轮喂进去的**已知的话** —— ⛔ 改它就要改判据（它就是"已知答案"）
const LINES: [&str; 3] =
    ["你好呀，请用一句话回答：今天天气怎么样？", "再问一句：你会数数吗？请从一数到五。", "最后一问：用一句话说说你现在的心情。"];

/// 灌进去的采样率（⭐ 16 kHz —— 🧪 实测：灌 24 kHz 它会听错）
const IN_RATE: u32 = 16_000;
/// 它出来的采样率（⭐ 24 kHz）
const OUT_RATE: u32 = 24_000;

fn main() {
    // ⭐ 轮数从命令行来（默认 1 —— ⚠️ 就是"只验一轮"那个老行为）
    let turns: usize = std::env::args().nth(1).and_then(|s| s.parse().ok()).unwrap_or(1).max(1);
    std::process::exit(match run(turns) {
        Ok(()) => 0,
        Err(why) => {
            eprintln!("⛔ {why}");
            2
        }
    });
}

fn run(turns: usize) -> Result<(), String> {
    let cfg = SessionConfig::from_env()?;
    println!("端点 {} · {}", cfg.host, cfg.path);
    println!("（密钥从环境变量读，⛔ 不打印）");
    println!("（⭐ 要连着聊 {turns} 轮 —— **同一条会话**，⛔ 中途不重开）\n");

    // ── ② 开会话（⭐ 只开**一次**，后面几轮都用它）──
    println!("② 开会话（起隧道 + 握手 + 等 session.created）");
    let mut s = WsSession::open(&cfg)?;
    println!("   ✅ 开了\n");

    let mut last_audio: Vec<i16> = Vec::new();
    let mut last_spoken = String::new();
    let mut last_heard = String::new();

    for i in 0..turns {
        let line = LINES[i % LINES.len()];
        println!("════ 第 {} 轮 ════", i + 1);

        // ── ① 合成这一轮的"输入音频" ──
        let pcm = synth_input(&cfg, line)?;
        println!("① 合成（TTS 念「{line}」）⇒ {} 个样本（{:.1} s @ {IN_RATE} Hz）", pcm.len(), pcm.len() as f64 / f64::from(IN_RATE));

        // ── ③ 灌音频（100 ms 一块；⭐ 末尾补静音）──
        let chunk = IN_RATE as usize / 10;
        for c in pcm.chunks(chunk) {
            s.send_audio(c)?;
            std::thread::sleep(Duration::from_millis(40));
        }
        // ⭐⭐ **必须补静音** —— 服务端的 VAD 靠"静音 800 ms"才判"说完了"；
        //    🧪 不补的话它**一直等、什么都不回**（见 `ws_session` 的坑 1）
        //    ⚠️ 而"连着聊"这件事**全靠它**：静音一到，这一轮才算说完，下一轮才有得收。
        s.send_audio(&vec![0i16; (IN_RATE as usize * 3) / 2])?;
        println!("③ 灌完了（末尾补了 1.5 s 静音）");

        // ── ④ 收这一轮的事件（⭐ 平台只认四种；协议细节在实现里）──
        let mut heard = String::new();
        let mut spoken = String::new();
        let mut audio: Vec<i16> = Vec::new();
        let deadline = Instant::now() + Duration::from_secs(25);
        let mut done = false;
        while Instant::now() < deadline && !done {
            match s.next_event(1200)? {
                Some(SessionEvent::Heard(t)) => {
                    heard = t.clone();
                    println!("   👂 它听成：{t}");
                }
                Some(SessionEvent::Spoken(t)) => {
                    spoken = t.clone();
                    println!("   🤖 它要说：{t}");
                }
                Some(SessionEvent::Audio(p)) => audio.extend_from_slice(&p),
                Some(SessionEvent::Done) => {
                    println!("   ⏹ 这一轮完了（收到 {} 样本音频）", audio.len());
                    done = true;
                }
                None => continue, // ⚠️ 这段时间没动静 —— **不是错**
            }
        }
        if !done {
            return Err(format!("第 {} 轮 25 s 内没收完（⚠️ 这条会话可能没在服务第二轮）", i + 1));
        }
        // ⭐⭐ 判据：**第二轮的"听到/要说"必须出得来**（⛔ 出不来 = 又写死在一问一答上了）
        if i > 0 {
            if heard.is_empty() {
                return Err(format!("⛔ 第 {} 轮的**字幕**没出来 ⇒ 这条会话没能连着聊", i + 1));
            }
            if spoken.is_empty() || audio.is_empty() {
                return Err(format!("⛔ 第 {} 轮没回话/没回音频 ⇒ 这条会话没能连着聊", i + 1));
            }
            println!("   ⭐ 第 {} 轮出得来 ⇒ **这条会话确实连着聊了**", i + 1);
        }
        last_heard = heard;
        last_spoken = spoken;
        last_audio = audio;
        println!();
    }
    s.close()?;
    println!("⭐ 挂断了（⛔ 没留半死的连接）\n");

    // ── ⑤ 闭环：拿**最后一轮**的音频跑一遍我们自己的 ASR ──
    println!("⑤ 闭环（把最后一轮的音频喂给我们自己的 ASR）");
    if last_audio.is_empty() {
        return Err("一段音频都没收到 ⇒ 这一步验不了".to_string());
    }
    let w = wav::from_pcm16(&last_audio, OUT_RATE, 1);
    let path = std::env::temp_dir().join("agp-realtime-out.wav");
    std::fs::write(&path, &w).map_err(|e| format!("写不了 {}：{e}", path.display()))?;
    println!("   {} 样本（{:.1} s）· 写成 {}", last_audio.len(), last_audio.len() as f64 / f64::from(OUT_RATE), path.display());

    let asr = AsrHttp::from_env(CurlTransport::default())?;
    let back = asr.hear(&w).map_err(|e| format!("ASR 没过：{e}"))?;
    let back = back.text.trim().to_string();

    println!("\n═══════════ 闭环（最后一轮）═══════════");
    println!("   ① 我们喂的  ：{}", LINES[(turns - 1) % LINES.len()]);
    println!("      它听成  ：{}", if last_heard.is_empty() { "⚠️ 没收到字幕" } else { &last_heard });
    println!("   ② 它要说的  ：{}", if last_spoken.is_empty() { "⚠️ 没收到文字" } else { &last_spoken });
    println!("      音频转回  ：{}", if back.is_empty() { "⚠️ 空" } else { &back });
    println!("   ③ ②和音频转回的是不是同一件事 ⇒ ⚠️ **人工看一眼**（程序不替你判「像不像话」）");
    let _ = std::io::stdout().flush();
    Ok(())
}

/// 让 TTS 念那句已知的话，拿回来的 wav 重采成 16 kHz 裸 PCM。
fn synth_input(cfg: &SessionConfig, line: &str) -> Result<Vec<i16>, String> {
    // ⚠️ 走**原生形状**那个端点（🧪 TTS 只认它，见 cmemory/03）
    let native = format!("https://{}/api/v1", cfg.host);
    let url = format!("{native}/services/aigc/multimodal-generation/generation");
    let body = json::write(&Json::obj(vec![
        ("model", Json::str("qwen3-tts-flash")),
        ("input", Json::obj(vec![("text", Json::str(line)), ("voice", Json::str("Cherry"))])),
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
