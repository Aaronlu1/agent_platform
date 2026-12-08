//! ⭐ **量三个数** —— 决定「语音那条路走甲（一站式）还是走乙（拼装式）」。
//!
//! ```text
//! measure models    ⭐ 这个 key 到底能用哪些模型（逐个探，⚠️ 慢、花一点额度）
//! measure image     ① omni 走 HTTP 带图片：几种传法哪个通
//! measure tts       ② TTS 走 HTTP 出不出音频：几种端点形状哪个通
//! measure latency   ③ 拼装式的端到端延时（omni 出文本 + TTS 出语音）
//! measure asr       ⑤ 「听」（语音 → 文本）走哪个端点、什么形状
//! measure all       ① ② ③（⛔ 不含 models / asr —— 那两条慢且花额度）
//! ```
//!
//! ⚠️ **会花钱 / 用额度**，所以 ⛔ 不在 `make check` 里。
//! ⛔ 密钥不进 argv（走 `CurlTransport` 那套：curl 配置 0600、用完即删）。
//!
//! ## ⚠️⚠️ 先说清：**没额度的时候，这个东西量不出任何结论**
//!
//! 每条都会回 `403 AccessDenied.Unpurchased`。那**不是**"这个传法不对"，
//! 而是"根本还没轮到验传法"。
//! ⭐ 所以它**自己会认这个错**：一旦看到 `Unpurchased`，
//!    它直接把结论打成「**这次量不了 —— 没额度**」，⛔ 不甩一屏红让人以为处处都坏。
//!    👉 这正是"**报错只许说知道的事实**"那条（上游日志准则）：
//!    403 只能说明没额度，**说不了**传法对不对。
//!
//! ## ⚠️ ③ 只量得到**拼装式那一半**
//!
//! `omni-realtime` 那一半**今天量不了** —— 它要 WebSocket 长连接 + 一整套会话协议
//! （建连 / 会话配置 / 音频帧 / 服务端 VAD…），那是**一个独立的工作项**，不是"加个用例"。
//!
//! ⭐ 但**先量拼装这一半是有道理的**：它给出的是**上界**。
//!    如果连"拼装式"都快到够用，那 realtime 那套复杂度就**不必上**了
//!    —— 这正是"从同一个预算里扣"那条的精神。

use std::process::ExitCode;
use std::time::Instant;

use brain_core::port::{Llm, Msg, Voice};
use brain_device::b64;
use brain_device::json::Json;
use brain_device::transport::Transport;
use brain_device::{CurlTransport, LlmHttp};

/// 响应体最多留这么多（够看清是什么，⛔ 不把一坨音频打进终端）。
const SNIPPET_MAX: usize = 700;

/// 清点模型时，**每个之间歇多久**。
///
/// ⚠️⚠️ 🧪 2026-12-06 栽过：不歇、连着快打 ⇒ 撞 429，
///     而 429 被读成"这个模型不能用" —— **一个由探测方式造成的假象**。
const THROTTLE_MS: u64 = 250;
/// 撞了限流重试几次。
const RETRY: usize = 2;
/// 重试前等多久（限流要等得比节流久）。
const RETRY_WAIT_MS: u64 = 2000;

/// 内置的测试图：一张 **16×16 的 PNG**。
///
/// ⚠️⚠️ **为什么不是 1×1** —— 🧪 2026-12-06 实测教训：
/// 一开始用的是 1×1 的 GIF，模型回的是
///
/// > `The image length and width do not meet the model restrictions.`
/// > `[height:1 or width:1 must be larger than 10]`
///
/// ⭐ 那**不是"传法不对"，是"测试图不对"** —— 而它长得**特别像**前者。
/// ⇒ 所以下面那张图用之前会**自检（含尺寸）**，尺寸不够就直接说"是图的问题"。
const TEST_IMAGE_B64: &str = "\
iVBORw0KGgoAAAANSUhEUgAAABAAAAAQCAIAAACQkWg2AAABlklEQVR42hXRURVEIQhFUSMYgQhGMAIRiGCEE8EIRiACEYhABCLMG7/ZrMt1jMEcyGAN9kAHNjgDBnfwBj6IQQ5q0IMxJnMikzXZE53Y5EyY3Mmb+CQmOalJzw8IUxBhCVtQwYQjIFzhCS6EkEIJLR9YzIUs1mIvdGGLs2BxF2/hi1jkoha9PrCZG9mszd7oxjZnw+Zu3sY3sclNbXp/QJmKKEvZiiqmHAXlKk9xJZRUSmn9gDENMZaxDTXMOAbGNZ7hRhhplNH2gcM8yGEd9kEPdjgHDvfwDn6IQx7q0OcD/wK/Sr4jv9hfkG/1N/x/Fx44BCQU9Pc94zIvclmXfdGLXc79j9/Lu/glLnmpS98PPOZDHuuxH/qwx3n/5ffxHv6IRz7q0e8DznTEWc521DHn+D/KdZ7jTjjplNP+gWAGEqxgBxpYcOIf/AYv8CCCDCro+EAyE0lWshNNLDn5P/MmL/Ekkkwq6fxAMQspVrELLaw49S/lFq/wIoosquj6QDMbaVazG22sOf2v8Dav8SaabKrp5geIAnAQC3NfwAAAAABJRU5ErkJggg==";

/// 从 PNG 的 IHDR 里读尺寸（⚠️ 只认 PNG）。
///
/// ⭐ 为什么要读它：见 [`TEST_IMAGE_B64`] 那段 —— **"图太小"和"传法不对"长得一模一样**，
///    判据得盯住这一点，不然下次还会被绕进去。
fn png_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let w = u32::from_be_bytes([bytes[16], bytes[17], bytes[18], bytes[19]]);
    let h = u32::from_be_bytes([bytes[20], bytes[21], bytes[22], bytes[23]]);
    Some((w, h))
}

/// 认图（看魔数，⛔ 不看扩展名 —— 扩展名会撒谎）。
fn sniff_mime(b: &[u8]) -> Option<&'static str> {
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        Some("image/png")
    } else if b.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some("image/jpeg")
    } else if b.starts_with(b"GIF8") {
        Some("image/gif")
    } else {
        None
    }
}

/// 要送进模型的那张图 → `(mime, base64)`。
///
/// ⭐ 默认用内置那张 16×16；也可以 `MEASURE_IMAGE=/path/to/照片.jpg` 用真照片试
///    （⚠️ 真照片才是终局 —— 内置那张只够验"这条路通不通"）。
fn test_image() -> Result<(String, String), String> {
    match std::env::var("MEASURE_IMAGE") {
        Ok(p) if !p.trim().is_empty() => {
            let p = p.trim();
            let bytes = std::fs::read(p).map_err(|e| format!("读不了 {p}：{e}"))?;
            let mime = sniff_mime(&bytes).ok_or_else(|| format!("认不出 {p} 是什么图（只认 PNG / JPEG / GIF）"))?;
            println!("   用的图：{p}（{} 字节 · {mime}）", bytes.len());
            Ok((mime.to_string(), b64::encode(&bytes)))
        }
        _ => Ok(("image/png".to_string(), TEST_IMAGE_B64.to_string())),
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let what = args.first().map(String::as_str).unwrap_or("all");

    let (base, key) = match env_config() {
        Ok(v) => v,
        Err(why) => {
            eprintln!("⛔ {why}");
            return ExitCode::from(2);
        }
    };

    println!("端点 {base}");
    println!("（密钥从环境变量读，⛔ 不打印）\n");

    let ctx = Ctx { base, key, transport: CurlTransport::default() };
    let mut verdicts: Vec<Verdict> = Vec::new();

    match what {
        "image" => verdicts.push(measure_image(&ctx)),
        "tts" => verdicts.push(measure_tts(&ctx)),
        "latency" => verdicts.push(measure_latency(&ctx)),
        // ⭐ 「丙」：**先不碰 WebSocket，把 HTTP 那条压延时**（两个杠杆 —— 见 `docs/实时语音-方案.md` §3）
        "opt" | "optimize" => verdicts.push(measure_optimize(&ctx)),
        // ⭐ 「甲」第一步：`openssl s_client` 隧道通不通（⛔ 不写协议）
        "ws" => verdicts.push(measure_ws_tunnel(&ctx)),
        // ⚠️ 这条**不进 `all`** —— 它要逐个探一百多个模型，慢且会花一点额度。
        "models" => verdicts.push(measure_models(&ctx)),
        "asr" => verdicts.push(measure_asr(&ctx)),
        "all" => {
            verdicts.push(measure_image(&ctx));
            verdicts.push(measure_tts(&ctx));
            verdicts.push(measure_latency(&ctx));
        }
        other => {
            eprintln!("⛔ 不认识的子命令 {other}（可选：models / image / tts / latency / asr / all）");
            return ExitCode::from(2);
        }
    }

    println!("\n═══════════ 结论 ═══════════");
    for v in &verdicts {
        println!("{}", v.render());
    }
    ExitCode::SUCCESS
}

// ─────────────────────────── 配置 ───────────────────────────

fn env_config() -> Result<(String, String), String> {
    let key_env = std::env::var("LLM_KEY_ENV").unwrap_or_else(|_| "DASHSCOPE_API_KEY".to_string());
    let key = std::env::var(&key_env).map_err(|_| format!("环境变量 {key_env} 没设"))?;
    if key.trim().is_empty() {
        return Err(format!("环境变量 {key_env} 是空的"));
    }
    let base = std::env::var("LLM_BASE_URL")
        .unwrap_or_else(|_| "https://maas.qianwenaiapi.com/compatible-mode/v1".to_string());
    Ok((base, key))
}

// ─────────────────────────── 探测的骨架 ───────────────────────────

struct Ctx {
    base: String,
    key: String,
    transport: CurlTransport,
}

struct Probe {
    label: &'static str,
    /// 原始那行（出错时的 curl 原因）。
    err: Option<String>,
    elapsed_ms: u128,
    /// ⭐ 首包 —— 流式时它就是"首字延时"；非流式时约等于总耗时。
    first_line_ms: Option<u128>,
    body: String,
}

impl Ctx {
    fn post(&self, label: &'static str, url: &str, body: &str) -> Probe {
        let headers = vec![
            ("Content-Type", "application/json".to_string()),
            ("Authorization", format!("Bearer {}", self.key)),
        ];
        let started = Instant::now();
        let mut first: Option<u128> = None;
        let mut collected = String::new();
        let mut on_line = |line: &str| {
            if first.is_none() {
                first = Some(started.elapsed().as_millis());
            }
            if collected.len() < SNIPPET_MAX {
                collected.push_str(line);
                collected.push('\n');
            }
        };
        let err = self.transport.post_lines(url, &headers, body, &mut on_line).err();
        Probe { label, err, elapsed_ms: started.elapsed().as_millis(), first_line_ms: first, body: collected }
    }

    fn url(&self, path: &str) -> String {
        format!("{}{}", self.base.trim_end_matches('/'), path)
    }

    /// 原生 API 的 base（`…/compatible-mode/v1` → `…/api/v1`）。
    fn native_url(&self, path: &str) -> String {
        let b = self.base.trim_end_matches('/').replace("/compatible-mode/v1", "/api/v1");
        format!("{b}{path}")
    }

    /// GET 一个路径，返回响应体。
    ///
    /// ⚠️ `Transport` 只有 POST，而 `/models` 是 GET ⇒ 这儿自己起一个 curl。
    /// ⛔ 密钥**同样不进 argv**（走 0600 配置，用完即删）—— 这条纪律不分 GET/POST。
    fn get(&self, url: &str) -> Result<String, String> {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt;

        let path = std::env::temp_dir().join(format!("agp-get-{}.conf", std::process::id()));
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)
            .map_err(|e| format!("写不了 {}：{e}", path.display()))?;
        let conf = format!(
            "silent\nshow-error\nmax-time = 60\nurl = \"{url}\"\nheader = \"Authorization: Bearer {}\"\n",
            self.key
        );
        f.write_all(conf.as_bytes()).map_err(|e| format!("写配置失败：{e}"))?;
        drop(f);

        let out = std::process::Command::new("curl").arg("--config").arg(&path).output();
        let _ = std::fs::remove_file(&path);

        let out = out.map_err(|e| format!("起不了 curl：{e}"))?;
        if !out.status.success() {
            return Err(format!("GET 失败：{}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(String::from_utf8_lossy(&out.stdout).into_owned())
    }
}

impl Probe {
    /// ⭐⭐ **端点根本不存在**（404）。
    ///
    /// ⚠️ 它和"没额度"是**两回事**，而且**这件事在没额度的时候也判得出来** ——
    ///    🧪 2026-12-06 实测：`/audio/speech` 回 **404**，
    ///    而 `/chat/completions` 和原生那条回 **403 Unpurchased**。
    ///    ⇒ ⭐ **404 的候选可以直接划掉**（路径就是错的），这不需要额度。
    fn endpoint_missing(&self) -> bool {
        self.err.as_deref().is_some_and(|e| e.contains("404"))
    }

    /// 这次失败**是不是没额度**？—— ⭐ 这几件事必须分清楚，⛔ 别混成一句"失败了"。
    fn is_no_quota(&self) -> bool {
        self.body.contains("Unpurchased") || self.body.contains("AccessDenied")
    }

    /// 模型名本身不存在。
    fn is_no_such_model(&self) -> bool {
        self.body.contains("model_not_found")
    }

    /// ⚠️⭐ 模型**嫌图不合规**（🧪 实测过的形状）。
    ///
    /// ⛔⛔ 这一支的结论和"传法不对"**正好相反**：
    ///    它抱怨图 ⇒ **说明它把图收下了、解析过了** ⇒ **传法是对的**。
    ///    只是图本身不合格（太小、格式不对…）。
    fn blames_the_image(&self) -> bool {
        self.body.contains("do not meet the model restrictions")
            || self.body.contains("must be larger than")
            || (self.body.contains("image") && self.body.contains("invalid"))
    }

    fn looks_like_audio(&self) -> bool {
        self.body.contains("\"audio\"") || self.body.contains("\"data\"") || self.body.contains("base64")
    }

    fn render(&self) -> String {
        let mut s = format!("── {} ──\n", self.label);
        s.push_str(&format!("   {} ms", self.elapsed_ms));
        if let Some(f) = self.first_line_ms {
            s.push_str(&format!("（首包 {f} ms）"));
        }
        s.push('\n');

        // ⚠️ 顺序有讲究：**最确定的排前面**。
        //    "端点不存在"是硬事实；"没额度"是硬事实但**推不出传法对错**。
        if self.endpoint_missing() {
            s.push_str("   ⛔ **这个端点不存在（404）** —— ⭐ 这条路可以直接划掉，不用等额度\n");
        } else if self.is_no_such_model() {
            s.push_str("   ⛔ 没有这个模型（model_not_found）\n");
        } else if self.is_no_quota() {
            s.push_str("   ⛔ 没额度（Unpurchased）—— ⚠️ 这**不能**说明传法对不对，只是还没轮到验\n");
        } else if let Some(e) = &self.err {
            s.push_str(&format!("   ⛔ {e}\n"));
        } else {
            s.push_str("   ✅ 通了\n");
        }
        if self.looks_like_audio() && !self.is_no_quota() {
            s.push_str("   ⭐ 响应里像是**音频**（出现了 audio/data/base64）\n");
        }
        // ⛔ 打印前先抹签名 —— 预签名 URL **本身就是凭据**（见 `llm_http::redact`）
        let body = brain_device::transport::redact(self.body.trim());
        let body = body.trim();
        if !body.is_empty() {
            s.push_str(&format!("   原样回来的前 {SNIPPET_MAX} 字节（⚠️ 预签名 URL 已抹）：\n"));
            for line in body.lines().take(6) {
                s.push_str(&format!("     {}\n", truncate(line, 300)));
            }
        }
        s
    }
}

/// 从原生形状的响应里取出音频 URL。
fn extract_audio_url(body: &str) -> Option<String> {
    let v = brain_device::json::parse(body).ok()?;
    v.get("output")?.get("audio")?.get("url")?.as_str().map(str::to_string)
}

// ⚠️ 原来这里有个本地 `download()` 自由函数（第三跳用）。
//    🧪 写判据时发现**测试拦不住它**（它会真去起 curl）⇒ 已搬进 `Transport::get`
//    （见 `llm_http.rs`，连同"签名不进 argv"那条纪律）。
//    ⭐ 第三跳本身还在 —— 它在 `measure_latency` 里调 `ctx.transport.get(u)`。
fn truncate(s: &str, n: usize) -> String {
    if s.chars().count() <= n {
        s.to_string()
    } else {
        let head: String = s.chars().take(n).collect();
        format!("{head}…（截断）")
    }
}

/// 整件事量出来的结论。
struct Verdict {
    title: &'static str,
    /// 这次到底量到了没有（⛔ 没量到就说没量到）。
    got: bool,
    notes: Vec<String>,
    /// 量出来的各个数。
    numbers: Vec<(String, u128)>,
    /// ⭐ **有意义的那个合计** —— 谁加谁由**调用方**定。
    /// ⛔ 不是"把所有数一锅加"：那样会把不相干的数（比如"整句耗时"）也算进去，
    ///    出来的是个**看着像结论的假数**。
    headline: Option<(String, u128)>,
}

impl Verdict {
    fn new(title: &'static str) -> Self {
        Self { title, got: false, notes: Vec::new(), numbers: Vec::new(), headline: None }
    }

    fn render(&self) -> String {
        let mut s = format!("\n▶ {}\n", self.title);
        if !self.got {
            s.push_str("   ⛔ **这次没量到** —— 见上面的原因。\n");
            s.push_str("   ⭐ 拿到免费额度之后重跑：platform.qianwenai.com/home/benefits\n");
        }
        for (k, v) in &self.numbers {
            s.push_str(&format!("   {k}：{v} ms\n"));
        }
        if let Some((label, v)) = &self.headline {
            s.push_str(&format!("   ⭐ {label} ≈ **{v} ms**\n"));
        }
        for n in &self.notes {
            s.push_str(&format!("   {n}\n"));
        }
        s
    }
}

// ─────────────────────────── ① 图片输入 ───────────────────────────

fn measure_image(ctx: &Ctx) -> Verdict {
    const TITLE: &str = "① 图片输入（HTTP）";
    println!("═══ {TITLE} ═══");

    // ⚠️ 先自检那张图（解码 + 魔数 + **尺寸**）——
    //    🧪 "图太小"和"传法不对"长得**一模一样**，不先排掉它，结论就会被带偏。
    let (mime, img_b64) = match test_image() {
        Ok(v) => v,
        Err(why) => {
            let mut v = Verdict::new(TITLE);
            v.notes.push(format!("⛔ {why}"));
            return v;
        }
    };
    match b64::decode(&img_b64) {
        Ok(bytes) => match png_size(&bytes) {
            Some((w, h)) if w >= 10 && h >= 10 => {
                println!("   用的图：{w}×{h} · {mime} · {} 字节\n", bytes.len());
            }
            Some((w, h)) => {
                let mut v = Verdict::new(TITLE);
                v.notes.push(format!(
                    "⛔ 测试图太小（{w}×{h}，模型要求 >10）—— 换一张；\
                     ⚠️ 它回的那个错**看起来像传法不对**，所以先排掉图的问题"
                ));
                return v;
            }
            None => {
                // 不是 PNG（用户给了照片）—— 尺寸读不了，但魔数认得出就够了
                if sniff_mime(&bytes).is_none() {
                    let mut v = Verdict::new(TITLE);
                    v.notes.push("⛔ 那张图既不是 PNG/JPEG/GIF —— 先换一张".into());
                    return v;
                }
                println!("   用的图：{mime} · {} 字节（非 PNG，尺寸读不了）\n", bytes.len());
            }
        },
        Err(why) => {
            let mut v = Verdict::new(TITLE);
            v.notes.push(format!("⛔ 图解不开：{why}"));
            return v;
        }
    }
    let data_uri = format!("data:{mime};base64,{img_b64}");
    let path = "/chat/completions";

    // 对照组：不带图。⭐ 没有它，后面两条失败就说明不了任何事
    let control = ctx.post(
        "对照组：不带图（证明模型本身通不通）",
        &ctx.url(path),
        r#"{"model":"qwen3.8-omni-flash","max_tokens":16,"messages":[{"role":"user","content":"说一个字"}]}"#,
    );
    println!("{}", control.render());

    // A · OpenAI 标准：content 是数组，image_url.url 是 data URI
    let body_a = format!(
        r#"{{"model":"qwen3.8-omni-flash","max_tokens":32,"messages":[{{"role":"user","content":[{{"type":"text","text":"这是什么？"}},{{"type":"image_url","image_url":{{"url":"{data_uri}"}}}}]}}]}}"#
    );
    let a = ctx.post("A · content 数组 + image_url.url（OpenAI 标准）", &ctx.url(path), &body_a);
    println!("{}", a.render());

    // B · 有些网关把 image_url 直接当字符串收
    let body_b = format!(
        r#"{{"model":"qwen3.8-omni-flash","max_tokens":32,"messages":[{{"role":"user","content":[{{"type":"text","text":"这是什么？"}},{{"type":"image_url","image_url":"{data_uri}"}}]}}]}}"#
    );
    let b = ctx.post("B · content 数组 + image_url 直接是字符串", &ctx.url(path), &body_b);
    println!("{}", b.render());

    // C · 同 A，但**关掉 thinking** ——
    //     🧪 上一轮带图那两条花了 **16–18 秒**（对照组只要 1.3 秒），
    //     因为模型在 `reasoning_content` 里长篇思考。
    //     ⭐ 这可能是**最大的一个延时杠杆**，值得单独试一次。
    let body_c = format!(
        r#"{{"model":"qwen3.8-omni-flash","max_tokens":32,"enable_thinking":false,"messages":[{{"role":"user","content":[{{"type":"text","text":"这是什么？"}},{{"type":"image_url","image_url":{{"url":"{data_uri}"}}}}]}}]}}"#
    );
    let c = ctx.post("C · 同 A 但 enable_thinking:false（试关掉思考）", &ctx.url(path), &body_c);
    println!("{}", c.render());

    let probes = [&control, &a, &b, &c];
    let mut v = Verdict::new(TITLE);

    // ⚠️ **必须把"带图的那几条"和"对照组"分开看** ——
    //    对照组通了只能说明"模型本身能用"，⛔ **一点都没说图片行不行**。
    //    （上一版这里用 `find(第一条通的)`，于是永远先报对照组 —— 正好把最关键的区分丢了。）
    let with_image: Vec<&str> =
        [&a, &b, &c].iter().filter(|p| p.err.is_none()).map(|p| p.label).collect();

    if !with_image.is_empty() {
        v.got = true;
        v.notes.push(format!("⭐⭐ **图片这条路通了** —— {} 条成功：", with_image.len()));
        for w in &with_image {
            v.notes.push(format!("     · {w}"));
        }
        // ⚠️ 顺便把**耗时**点出来 —— 🧪 带图那几条 16~18 秒（模型在 thinking），
        //    这个数对"机器人看东西"是决定性的。C 那条就是试关掉 thinking 的。
        if let Some(slow) = [&a, &b, &c].iter().filter(|p| p.err.is_none()).max_by_key(|p| p.elapsed_ms) {
            if slow.elapsed_ms > 5000 {
                v.notes.push(format!(
                    "⚠️ 而且**很慢**：最慢那条 {} ms —— 模型在 thinking（响应里有 `reasoning_content`）",
                    slow.elapsed_ms
                ));
            }
        }
        if let Some(fast) = [&c].iter().find(|p| p.err.is_none()) {
            let best = [&a].iter().find(|p| p.err.is_none()).map(|p| p.elapsed_ms).unwrap_or(0);
            v.notes.push(format!(
                "   ⭐ C（关掉 thinking）{} ms · A（不关）{} ms —— **这个差就是 thinking 的账**",
                fast.elapsed_ms, best
            ));
        }
    } else if let Some(hit) = [&a, &b, &c].iter().find(|p| p.blames_the_image()) {
        // ⭐⭐ 模型**嫌图不合规** ⇒ 说明它**把图收下了、解析过了** ⇒ **传法是对的**。
        //     ⛔ 这和"传法不对"是**相反**的结论，别混。
        v.got = true;
        v.notes.push(format!("⭐ **传法被接受了**（{}）—— 模型嫌的是**图**，不是嫌传法", hit.label));
    } else {
        if control.err.is_none() {
            v.notes.push("⚠️ **对照组通了、带图的那几条没通** ⇒ 模型没问题，问题出在**图片这条路上**".into());
        } else if control.is_no_quota() {
            v.notes.push("⚠️ 连**对照组**都没额度 ⇒ 图片那几条的失败**说明不了**传法对错".into());
        }
        if probes.iter().any(|p| p.is_no_such_model()) {
            v.notes.push("⚠️ 出现 model_not_found ⇒ 模型名不对".into());
        }
    }
    v
}

// ─────────────────────────── ② TTS ───────────────────────────

fn measure_tts(ctx: &Ctx) -> Verdict {
    println!("═══ ② TTS 走 HTTP ═══");
    let model = "qwen3-tts-flash";

    // A · OpenAI 的 TTS 端点形状
    let a = ctx.post(
        "A · POST /audio/speech（OpenAI TTS 形状）",
        &ctx.url("/audio/speech"),
        &format!(r#"{{"model":"{model}","input":"你好，我是小小白。","voice":"Cherry","response_format":"wav"}}"#),
    );
    println!("{}", a.render());

    // B1 · 走 chat/completions，要 audio 模态，**voice 放顶层**
    //      （🧪 上一轮 B2 报「The voice property is required」⇒ 它认这个形状，只是位置不对）
    let b1 = ctx.post(
        "B1 · chat/completions + modalities:[audio] + **顶层 voice**",
        &ctx.url("/chat/completions"),
        &format!(
            r#"{{"model":"{model}","modalities":["audio"],"voice":"Cherry","messages":[{{"role":"user","content":"你好，我是小小白。"}}]}}"#
        ),
    );
    println!("{}", b1.render());

    // B2 · 同一个形状，但 voice 嵌在 audio 里（🧪 上一轮报"voice 必填"的就是它）
    let b2 = ctx.post(
        "B2 · chat/completions + modalities:[audio] + audio.voice（上一轮报「voice 必填」的那条）",
        &ctx.url("/chat/completions"),
        &format!(
            r#"{{"model":"{model}","modalities":["audio"],"audio":{{"voice":"Cherry","format":"wav"}},"messages":[{{"role":"user","content":"你好，我是小小白。"}}]}}"#
        ),
    );
    println!("{}", b2.render());

    // C · DashScope 原生那条路的形状
    let c = ctx.post(
        "C · POST /api/v1/services/aigc/multimodal-generation/generation（原生形状）",
        &ctx.native_url("/services/aigc/multimodal-generation/generation"),
        &format!(r#"{{"model":"{model}","input":{{"text":"你好，我是小小白。","voice":"Cherry"}}}}"#),
    );
    println!("{}", c.render());

    // D · 对照组：拿一个**纯文本**模型走同样形状，看形状本身对不对
    let d = ctx.post(
        "D · 对照组：纯文本模型走 A 那个端点",
        &ctx.url("/audio/speech"),
        r#"{"model":"qwen3.8-flash","input":"你好","voice":"Cherry"}"#,
    );
    println!("{}", d.render());

    let probes = [&a, &b1, &b2, &c, &d];
    let mut v = Verdict::new("② TTS（HTTP）");

    // ⭐⭐ **没额度也能出的那条结论**：404 的候选可以直接划掉。
    //     🧪 2026-12-06 实测：`/audio/speech` 回 404 ⇒ TTS **不走** OpenAI 那个端点。
    let ruled_out: Vec<&str> = probes.iter().filter(|p| p.endpoint_missing()).map(|p| p.label).collect();
    if !ruled_out.is_empty() {
        v.got = true;
        v.notes.push("⭐ **已经能划掉的**（404，端点根本不存在）：".into());
        for r in ruled_out {
            v.notes.push(format!("     · {r}"));
        }
    }

    if let Some(hit) = probes.iter().find(|p| p.err.is_none()) {
        v.got = true;
        v.notes.push(format!("⭐⭐ **通了**：{}", hit.label));
        if hit.looks_like_audio() {
            v.notes.push("   ⭐ 响应里有音频 —— ⚠️ 但见 `extract_audio_url`：".into());
            v.notes.push("   🧪 它给的是个**预签名 URL**，⛔ 不是内联 base64 ⇒ **还要一跳去下载**".into());
        }
    } else if probes.iter().any(|p| p.is_no_quota()) {
        v.notes.push("⚠️ 还有 Unpurchased ⇒ 那几条的形状对不对**还没轮到验**".into());
    }
    v
}

// ─────────────────────────── ④ 清点可用模型 ───────────────────────────

/// 一个模型对这个 key 来说处于什么状态。
///
/// ⚠️⚠️ **这几档必须分开** —— 🧪 2026-12-06 栽过一次：
///    一开始只分"能不能用 / 有没有额度"两档，于是把**限流**、**没开通**、
///    **端点不对口**全揉进了一档，报出一个**看起来像结论的假结论**
///    （"73 个有权限但端点不对口" —— 其实里面大半是我自己探得太密撞的 429）。
///    ⭐ 同上游那条：**检查器自己会说谎** ⇒ 档要分够细，而且**负向要验**。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ModelState {
    /// ✅ 调通了。
    Works,
    /// ⛔ **没额度**（`AccessDenied.Unpurchased`）—— 充值 / 领免费额度能解。
    NoQuota,
    /// ⛔ **没开通 / 没权限**（`access_denied`）—— ⚠️ 和"没额度"**不是一回事**。
    NoAccess,
    /// ⛔ **产品没单独开通**（`The product is not activated`）。
    NotActivated,
    /// ⏳ **限流**（429 `limit_requests`）—— ⚠️ **这是我探得太密**，不是它的状态。
    RateLimited,
    /// ❓ 没这个模型。
    NoSuchModel,
    /// 🟡 别的（真·形状不对口：图片 / embedding / 语音走别的端点）。
    EndpointMismatch,
}

impl ModelState {
    fn mark(&self) -> &'static str {
        match self {
            ModelState::Works => "✅",
            ModelState::NoQuota | ModelState::NoAccess | ModelState::NotActivated => "⛔",
            ModelState::RateLimited => "⏳",
            ModelState::NoSuchModel => "❓",
            ModelState::EndpointMismatch => "🟡",
        }
    }
    fn label(&self) -> &'static str {
        match self {
            ModelState::Works => "能用",
            ModelState::NoQuota => "没额度",
            ModelState::NoAccess => "没开通（access_denied）",
            ModelState::NotActivated => "产品没单独开通",
            ModelState::RateLimited => "限流（429）—— 是探太密，不是它的状态",
            ModelState::NoSuchModel => "没这个模型",
            ModelState::EndpointMismatch => "端点不对口（图片/向量/语音那些）",
        }
    }
    /// ⏳ 限流是**要重试**的，不是结论。
    fn worth_retry(&self) -> bool {
        matches!(self, ModelState::RateLimited)
    }
}

/// 把一次回话分成档。
///
/// ⚠️ **顺序要紧**：先认最具体的码，最后才落到"别的"。
fn classify(p: &Probe) -> ModelState {
    if p.err.is_none() {
        return ModelState::Works;
    }
    let b = &p.body;
    if b.contains("model_not_found") || b.contains("Model not exist") {
        ModelState::NoSuchModel
    } else if b.contains("Unpurchased") {
        ModelState::NoQuota
    } else if b.contains("limit_requests") || b.contains("rate limit") {
        ModelState::RateLimited
    } else if b.contains("not activated") {
        ModelState::NotActivated
    } else if b.contains("access_denied") || b.contains("Access denied") {
        ModelState::NoAccess
    } else {
        ModelState::EndpointMismatch
    }
}

fn measure_models(ctx: &Ctx) -> Verdict {
    const TITLE: &str = "④ 这个 key 能用哪些模型";
    println!("═══ {TITLE} ═══");

    let raw = match ctx.get(&ctx.url("/models")) {
        Ok(v) => v,
        Err(why) => {
            let mut v = Verdict::new(TITLE);
            v.notes.push(format!("⛔ 拉不到模型清单：{why}"));
            return v;
        }
    };
    let Ok(list) = brain_device::json::parse(&raw) else {
        let mut v = Verdict::new(TITLE);
        v.notes.push("⛔ 清单不是合法 JSON".into());
        return v;
    };
    let mut ids: Vec<String> = list
        .get("data")
        .and_then(brain_device::json::Json::as_arr)
        .map(|a| a.iter().filter_map(|m| m.get("id").and_then(brain_device::json::Json::as_str)).map(str::to_string).collect())
        .unwrap_or_default();
    ids.sort();

    println!("   清单里 {} 个模型 —— 逐个探（⚠️ 每个之间歇 {THROTTLE_MS} ms，免得撞限流）\n", ids.len());

    let mut got_any = false;
    let mut tally: Vec<(ModelState, Vec<String>)> = Vec::new();
    for (i, id) in ids.iter().enumerate() {
        // ⚠️⚠️ **必须歇** —— 🧪 不歇的话会撞 429，
        //     而 429 会被读成"这个模型不能用" —— **一个由探测方式造成的假象**。
        if i > 0 {
            std::thread::sleep(std::time::Duration::from_millis(THROTTLE_MS));
        }

        let mut st = ModelState::EndpointMismatch;
        let mut ms = 0;
        for attempt in 0..=RETRY {
            // ⚠️ max_tokens=1 + 一个字 —— 只为了问"我能用你吗"，⛔ 不浪费额度
            let body = format!(
                r#"{{"model":"{id}","max_tokens":1,"messages":[{{"role":"user","content":"1"}}]}}"#
            );
            let p = ctx.post("", &ctx.url("/chat/completions"), &body);
            st = classify(&p);
            ms = p.elapsed_ms;
            if st.worth_retry() && attempt < RETRY {
                // ⏳ 限流 ⇒ 等久一点再来（⛔ 别把它当结论）
                std::thread::sleep(std::time::Duration::from_millis(RETRY_WAIT_MS));
                continue;
            }
            break;
        }

        if matches!(st, ModelState::Works | ModelState::EndpointMismatch) {
            got_any = true;
        }
        println!("   {} {:<46} {:>6} ms", st.mark(), id, ms);
        match tally.iter_mut().find(|(s, _)| *s == st) {
            Some((_, v)) => v.push(id.clone()),
            None => tally.push((st, vec![id.clone()])),
        }
    }

    let mut v = Verdict::new(TITLE);
    v.got = got_any;
    println!();

    // 按状态归拢 —— 顺序固定，读起来才顺
    for st in [
        ModelState::Works,
        ModelState::EndpointMismatch,
        ModelState::NoQuota,
        ModelState::NoAccess,
        ModelState::NotActivated,
        ModelState::RateLimited,
        ModelState::NoSuchModel,
    ] {
        if let Some((_, list)) = tally.iter().find(|(s, _)| *s == st) {
            if list.is_empty() {
                continue;
            }
            v.notes.push(format!("{} **{}** —— {} 个：", st.mark(), st.label(), list.len()));
            for m in list {
                v.notes.push(format!("     · {m}"));
            }
        }
    }
    let rate_limited = tally.iter().find(|(s, _)| *s == ModelState::RateLimited).map(|(_, v)| v.len()).unwrap_or(0);
    if rate_limited > 0 {
        v.notes.push(format!(
            "⚠️ 有 {rate_limited} 个是 ⏳ 限流 —— ⭐ **那不是它们的状态，是我探得太密**；\
             重跑一次（或者把 THROTTLE_MS 调大）"
        ));
    }
    v.notes.push("🟡 那些是**真·端点不对口**（图片生成 / embedding / 语音本来就不走 /chat/completions）".into());
    v.notes.push("⛔ 「没额度」和「没开通」是**两回事** —— 前者充值/领免费额度能解，后者要在控制台单独开通".into());
    v
}

// ─────────────────────────── ⑤ ASR（语音 → 文本）───────────────────────────

/// 量：**"听"这条路走哪个端点、什么形状**。
///
/// ⭐ 这条测量有个好处：它**自己造音频再喂回去** ——
///    先用我们自己那把嗓子说一句**已知的话**，再把那段 wav 喂给 ASR，
///    看它能不能**转回同一句话**。
///    ⇒ 于是"通不通"不是看有没有报错，而是看**转回来对不对**（闭环可验）。
fn measure_asr(ctx: &Ctx) -> Verdict {
    const TITLE: &str = "⑤ ASR（语音 → 文本）";
    println!("═══ {TITLE} ═══");

    let mut v = Verdict::new(TITLE);

    // ── 先造一段音频（**知道原话是什么**）──
    let said = "今天天气不错";
    println!("   先用自己的嗓子说一句「{said}」…");
    let tts = brain_device::TtsHttp::new(
        CurlTransport::default(),
        ctx.key.clone(),
        brain_device::transport::native_base(&ctx.base),
        "qwen3-tts-flash",
        "Cherry",
    );
    let wav = match tts.say(said) {
        Ok(w) => w,
        Err(why) => {
            println!("   ⛔ 造音频失败：{}", truncate(&why, 200));
            v.notes.push("⛔ **音频都造不出来**，这条路量不了".into());
            return v;
        }
    };
    println!("   造好了：{} 字节的 wav", wav.len());

    // ⭐⭐ **拆开再用我们自己的头包回去** ——
    //     这样验的不只是"ASR 收 wav"，还有"**我们造的 wav 它收**"。
    //     🎯 浏览器那条路正是这么走的：它发**裸 PCM**，服务端套头（见 `device::wav`）。
    let (samples, rate, ch) = match brain_device::wav::pcm16(&wav) {
        Ok(v) => v,
        Err(why) => {
            println!("   ⛔ 拆不开：{why}");
            v.notes.push("⛔ **连自己造出来的 wav 都拆不开** —— 先修 `device::wav`".into());
            return v;
        }
    };
    let rebuilt = brain_device::wav::from_pcm16(&samples, rate, ch);
    println!(
        "   拆开再包回去：{} 个采样 · {rate} Hz · {ch} 声道 · {} 字节",
        samples.len(),
        rebuilt.len()
    );
    // ⚠️ **不比字节**：TTS 那个是**流式 wav**（长度字段是占位值），
    //    我们包出来的填的是真长度 —— 字节当然不一样。
    //    ⭐ 要比的是**内容**（PCM 一模一样），那才是"头写对了"的意思。
    let same_pcm = brain_device::wav::pcm16(&rebuilt).map(|(s, _, _)| s) == Ok(samples.clone());
    println!("   PCM 内容{}", if same_pcm { "一模一样 ✓" } else { "⛔ 对不上" });
    println!();

    let data_uri = format!("data:audio/wav;base64,{}", b64::encode(&rebuilt));

    let model = "qwen3-asr-flash";
    let native = ctx.native_url("/services/aigc/multimodal-generation/generation");

    // A · 原生端点，content 里放 `{"audio": data-uri}`（DashScope 多模态那套）
    let a = ctx.post(
        "A · 原生端点 · content:[{audio: data-uri}]",
        &native,
        &format!(
            r#"{{"model":"{model}","input":{{"messages":[{{"role":"user","content":[{{"audio":"{data_uri}"}}]}}]}}}}"#
        ),
    );
    println!("{}", a.render());

    // B · OpenAI 那套 `input_audio`
    let b = ctx.post(
        "B · /chat/completions · content:[{input_audio}]（OpenAI 形状）",
        &ctx.url("/chat/completions"),
        &format!(
            r#"{{"model":"{model}","messages":[{{"role":"user","content":[{{"type":"input_audio","input_audio":{{"data":"{}","format":"wav"}}}}]}}]}}"#,
            b64::encode(&wav)
        ),
    );
    println!("{}", b.render());

    // C · 原生端点，input 直接给 audio
    let c = ctx.post(
        "C · 原生端点 · input.audio",
        &native,
        &format!(r#"{{"model":"{model}","input":{{"audio":"{data_uri}"}}}}"#),
    );
    println!("{}", c.render());

    // D · 对照组：纯文本（证明"这条端点对它是通的"）
    let d = ctx.post(
        "D · 对照组 · 同型号纯文本",
        &ctx.url("/chat/completions"),
        &format!(r#"{{"model":"{model}","max_tokens":8,"messages":[{{"role":"user","content":"1"}}]}}"#),
    );
    println!("{}", d.render());

    let probes = [&a, &b, &c, &d];
    // ⭐ **判据不是"没报错"，是"转回来的对不对"**
    for (i, p) in [&a, &b, &c].iter().enumerate() {
        if p.err.is_none() {
            let back = p.body.contains(said) || p.body.contains("天气");
            v.got = true;
            v.notes.push(format!(
                "🎯 {} 通了 —— {}",
                ["A", "B", "C"][i],
                if back { "而且**转回来的就是原话** ✓" } else { "但转回来的**不是原话** —— ⚠️ 形状对、内容不对，得看返回体" }
            ));
            v.notes.push(format!("   原样：{}", truncate(p.body.trim(), 200)));
        }
    }
    if v.got {
        v.notes.push(
            "⭐⭐ 而且这条是**闭环**的：那段 wav 是**我们自己拆开再包回去**的 \
             ⇒ **「浏览器发裸 PCM、服务端套 WAV 头」这条路是通的**（⛔ 不需要 ffmpeg/opus）"
                .into(),
        );
    }
    if !v.got {
        if probes.iter().any(|p| p.endpoint_missing()) {
            v.notes.push("⛔ 有 404 —— 那几条端点不存在".into());
        }
        if probes.iter().any(|p| p.is_no_quota()) {
            v.notes.push("⛔ 有 Unpurchased —— 那个模型没额度".into());
        }
        v.notes.push("⭐ 三条形状都没通 ⇒ 换个形状再试（看上面各自的原样返回）".into());
    }
    v
}

// ─────────────────────────── ③ 拼装式延时 ───────────────────────────

/// 一个只用来记时间的表 —— ⭐ 首字延时**只有套在传输层才看得到**
/// （`Llm::chat` 是阻塞的，它不告诉你"第一个字什么时候到的"）。
#[derive(Default)]
struct Clock {
    started: std::cell::Cell<Option<Instant>>,
    first_line_ms: std::cell::Cell<Option<u128>>,
}

impl Clock {
    fn begin(&self) {
        self.started.set(Some(Instant::now()));
        self.first_line_ms.set(None);
    }
    fn first_ms(&self) -> Option<u128> {
        self.first_line_ms.get()
    }
    fn total_ms(&self) -> Option<u128> {
        self.started.get().map(|s| s.elapsed().as_millis())
    }
}

/// 给真传输套一层计时（`Transport` 的装饰器）。
///
/// ⚠️ 用 `Rc`（⛔ 不是 `Arc`）是因为 `Timed` 会被**移进** `LlmHttp` ——
///    移进去之后就拿不到它了，所以时间记在一张**外面还留着一份**的表上。
///    ⭐ 而这张表里是 `Cell`（不是 `Sync`），这儿又是单线程 ⇒ **`Rc` 才对**。
struct Timed<T> {
    inner: T,
    clock: std::rc::Rc<Clock>,
}

impl<T: brain_device::transport::Transport> brain_device::transport::Transport for Timed<T> {
    fn post_lines(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: &str,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        let clock = &self.clock;
        let mut wrapper = |line: &str| {
            if clock.first_line_ms.get().is_none() {
                if let Some(s) = clock.started.get() {
                    clock.first_line_ms.set(Some(s.elapsed().as_millis()));
                }
            }
            on_line(line);
        };
        self.inner.post_lines(url, headers, body, &mut wrapper)
    }

    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        self.inner.get(url)
    }
}

fn measure_latency(ctx: &Ctx) -> Verdict {
    println!("═══ ③ 拼装式端到端延时 ═══");
    println!("⚠️ 只量**拼装式那一半**（模型出文本 + TTS 出语音）。");
    println!("   ⛔ realtime 那一半要 WebSocket + 一整套会话协议，**不是加个用例的事**。");
    println!("   ⭐ 但拼装这一半给出的是**上界** —— 它够快的话，realtime 那套复杂度就不必上。\n");

    let mut v = Verdict::new("③ 拼装式端到端延时（上界）");
    let mut hop1_first: Option<u128> = None;
    let mut hop1_total: Option<u128> = None;
    let mut hop2: Option<u128> = None;
    let mut hop3: Option<u128> = None;

    // ── 第一跳：模型出文本（走我们自己的客户端，流式 —— 所以能看**首字**）──
    let model = std::env::var("LLM_MODEL").unwrap_or_else(|_| "qwen3.8-flash".to_string());
    let mut cfg = brain_device::Config::dashscope(model.clone());
    cfg.base_url = ctx.base.clone();

    let clock = std::rc::Rc::new(Clock::default());
    clock.begin();
    let timed = Timed { inner: CurlTransport::default(), clock: std::rc::Rc::clone(&clock) };
    let mut llm = LlmHttp::new(cfg, timed, ctx.key.clone());

    match llm.chat(&[Msg::user("用一句话介绍一下你自己")], &[]) {
        Ok(out) => {
            let first = clock.first_ms().unwrap_or(0);
            let total = clock.total_ms().unwrap_or(0);
            println!("   第一跳 · {model}");
            println!("      首字 {first} ms · 整句 {total} ms");
            println!("      （它说：{}）\n", truncate(out.text.trim(), 60));
            v.numbers.push((format!("第一跳 · {model} 首字（体感用这个）"), first));
            v.numbers.push((format!("第一跳 · {model} 整句"), total));
            hop1_first = Some(first);
            hop1_total = Some(total);
        }
        Err(why) => {
            if why.contains("Unpurchased") {
                v.notes.push("⚠️ 第一跳就没额度 —— 延时量不了".into());
            } else {
                v.notes.push(format!("⛔ 第一跳出错：{}", truncate(&why, 200)));
            }
        }
    }

    // ── 第二跳：TTS 生成 ──
    // ⭐ 走 ② 里**已验证能通**的原生形状。
    // ⛔ 上一版这里写死了 `/audio/speech` —— 而那条早被证伪（404），
    //    于是整个 ③ 白跑一趟。**把探针的结论接回来，别让两条用例各说各话。**
    let mut audio_url: Option<String> = None;
    if hop1_first.is_some() {
        let b = ctx.post(
            "第二跳 · TTS 生成（原生形状）",
            &ctx.native_url("/services/aigc/multimodal-generation/generation"),
            r#"{"model":"qwen3-tts-flash","input":{"text":"你好，我是小小白，一个会走路的桌面机器人。","voice":"Cherry"}}"#,
        );
        println!("{}", b.render());
        if b.err.is_none() {
            v.numbers.push(("第二跳 · TTS 生成（出 URL）".to_string(), b.elapsed_ms));
            hop2 = Some(b.elapsed_ms);
            audio_url = extract_audio_url(&b.body);
            if audio_url.is_none() {
                v.notes.push("⚠️ TTS 通了，但**没从响应里找到音频 URL** —— 形状可能又变了".into());
            }
        } else {
            v.notes.push("⚠️ 第二跳没过 —— ⭐ 看 ② 的结果确认 TTS 该走哪条".into());
        }
    }

    // ── 第三跳：把音频下下来 ──
    // ⭐ 这一跳是**量出来的意外收获**：本来以为 TTS 直接吐字节，
    //    实测它只给一个预签名 URL —— 于是拼装式**又多了一跳**。
    if let Some(u) = &audio_url {
        let started = Instant::now();
        match ctx.transport.get(u) {
            Ok(bytes) => {
                let ms = started.elapsed().as_millis();
                let head = &bytes[..4.min(bytes.len())];
                println!("   第三跳 · 下载音频：{ms} ms · {} 字节", bytes.len());
                println!("      头 4 字节 {head:?}（WAV 应该是 b\"RIFF\"）\n");
                v.numbers.push(("第三跳 · 下载音频".to_string(), ms));
                hop3 = Some(ms);
            }
            Err(why) => v.notes.push(format!("⛔ 第三跳失败：{why}")),
        }
    }

    // ⭐ 只有**三跳都成了**才算真量到；合计由这里明确指定（⛔ 不是把上面几个数一锅加）
    if let (Some(first), Some(total), Some(g), Some(dl)) = (hop1_first, hop1_total, hop2, hop3) {
        v.got = true;
        v.headline = Some(("体感端到端（首字 + TTS 生成 + 下载）".to_string(), first + g + dl));
        v.notes.push(format!(
            "（另一个口径：整句 {total} + TTS {g} + 下载 {dl} = {} ms）",
            total + g + dl
        ));
        v.notes.push("⭐ 拿这个数去跟 `omni-realtime` 全包比 —— 比它快就没必要上 WebSocket 那套".into());
        v.notes.push("⚠️ 而且这还是**没有播放**的账：真出声还要加一层播放缓冲".into());
    }

    v
}

// ═══════════════ ⭐⭐ 「丙」：⛔ 不碰 WebSocket，先把 HTTP 那条压延时 ═══════════════
//
// 见 `docs/实时语音-方案.md` §2（丙）· §3 第一步。两个杠杆：
//   ① `enable_thinking:false` 对**文字对话**的影响（🧪 带图那次：16.9 s → 1.0 s）
//   ② **流水线**：一出**第一句完整**就交 TTS（⛔ 不等全篇说完）
//
// ⭐ 为什么值得先量：这两个杠杆**都很便宜**，而且它们量出来的数**可能直接把
//    「手写 WebSocket 帧编解码」的必要性消掉**（同 `cmemory/01` 那条"先量再决定"）。

/// 一次**流式**回复量出来的几个时刻。
struct Streamed {
    /// 模型开始出话（"首字"）
    first_ms: Option<u128>,
    /// ⭐ **第一句说完** —— 流水线就卡在这个点上
    first_sentence_ms: Option<u128>,
    /// 那句话本身（要拿它去喂 TTS —— 数字得对得上，⛔ 不能用一句写死的假话）
    first_sentence: String,
    /// 整条回复说完
    total_ms: u128,
    text: String,
    err: Option<String>,
}

/// 找到**第一句话的结束位置**（返回**含终止符**的字节下标）。
///
/// ⚠️ 只认中文句号/问号/叹号 + ASCII 的 `!` `?` + 换行 —— ⛔ **不认 `.`**：
///    流式攒字的时候，"3." 这种半截小数点会**假触发**（把一句切成两半）。
fn first_sentence_end(text: &str) -> Option<usize> {
    for (i, ch) in text.char_indices() {
        if matches!(ch, '。' | '！' | '？' | '!' | '?' | '\n') {
            return Some(i + ch.len_utf8());
        }
    }
    None
}

/// 流式问一次，把"首字 / 第一句 / 整句"三个时刻都记下来。
///
/// ⚠️ 为什么自己写而不用 [`Ctx::post`]：那个**只留前 700 字节**（够"看一眼形状"），
///    ⛔ 不够攒出一句完整的话来。这里是**为了攒话**才另起一炉。
fn stream_reply(ctx: &Ctx, label: &str, body: &str) -> Streamed {
    let url = ctx.url("/chat/completions");
    let headers = vec![
        ("Content-Type", "application/json".to_string()),
        ("Authorization", format!("Bearer {}", ctx.key)),
    ];
    let started = Instant::now();
    let mut s = Streamed {
        first_ms: None,
        first_sentence_ms: None,
        first_sentence: String::new(),
        total_ms: 0,
        text: String::new(),
        err: None,
    };

    let mut on_line = |line: &str| {
        let Some(rest) = line.strip_prefix("data:") else { return };
        let rest = rest.trim();
        if rest.is_empty() || rest == "[DONE]" {
            return;
        }
        let Ok(v) = brain_device::json::parse(rest) else { return };
        let delta = v
            .get("choices")
            .and_then(Json::as_arr)
            .and_then(|c| c.first())
            .and_then(|c| c.get("delta"))
            .and_then(|d| d.get("content"))
            .and_then(Json::as_str);
        let Some(d) = delta else { return };
        if d.is_empty() {
            return;
        }
        let now = started.elapsed().as_millis();
        if s.first_ms.is_none() {
            s.first_ms = Some(now);
        }
        s.text.push_str(d);
        if s.first_sentence_ms.is_none() {
            if let Some(end) = first_sentence_end(&s.text) {
                s.first_sentence_ms = Some(now);
                s.first_sentence = s.text[..end].trim().to_string();
            }
        }
    };

    if let Err(why) = ctx.transport.post_lines(&url, &headers, body, &mut on_line) {
        s.err = Some(why);
    }
    s.total_ms = started.elapsed().as_millis();
    if s.text.is_empty() && s.err.is_none() {
        s.err = Some("它一个字都没出（⚠️ 看上面原样回来的东西）".to_string());
    }

    println!(
        "   {label}：首字 {} · 第一句 {} · 整句 {} ms",
        ms(s.first_ms),
        ms(s.first_sentence_ms),
        s.total_ms
    );
    s
}

fn ms(v: Option<u128>) -> String {
    match v {
        Some(v) => format!("{v} ms"),
        None => "（没出来）".to_string(),
    }
}

/// 拼一条流式对话的请求体（`thinking = Some(false)` 就是**关思考**那一版）。
fn chat_body(model: &str, ask: &str, thinking: Option<bool>) -> String {
    let mut items = vec![
        ("model", Json::str(model)),
        ("stream", Json::Bool(true)),
        ("max_tokens", Json::num(256.0)),
        (
            "messages",
            Json::Arr(vec![Json::obj(vec![("role", Json::str("user")), ("content", Json::str(ask))])]),
        ),
    ];
    if let Some(t) = thinking {
        items.push(("enable_thinking", Json::Bool(t)));
    }
    brain_device::json::write(&Json::obj(items))
}

/// TTS 一次，并把音频**真的下下来** ⇒ `(生成 ms, 下载 ms, 字节)`。
///
/// ⚠️ 两跳都要量：TTS 只给一个**预签名 URL**（🧪 实测），下载是另一跳。
fn tts_once(ctx: &Ctx, text: &str) -> Result<(u128, u128, usize), String> {
    let body = brain_device::json::write(&Json::obj(vec![
        ("model", Json::str("qwen3-tts-flash")),
        ("input", Json::obj(vec![("text", Json::str(text)), ("voice", Json::str("Cherry"))])),
    ]));
    let p = ctx.post(
        "TTS（原生形状）",
        &ctx.native_url("/services/aigc/multimodal-generation/generation"),
        &body,
    );
    if let Some(e) = &p.err {
        return Err(format!("TTS 没过：{e}"));
    }
    if p.is_no_quota() || p.is_no_such_model() {
        return Err(format!("TTS 没量到（{}）", truncate(p.body.trim(), 120)));
    }
    let url = extract_audio_url(&p.body).ok_or_else(|| "TTS 通了，但响应里没找到音频 URL".to_string())?;
    let t = Instant::now();
    let bytes = ctx.transport.get(&url)?;
    Ok((p.elapsed_ms, t.elapsed().as_millis(), bytes.len()))
}

fn measure_optimize(ctx: &Ctx) -> Verdict {
    println!("═══ ⑥「丙」：⛔ 不碰 WebSocket，先把 HTTP 那条压延时 ═══");
    println!("   ⭐ 两个杠杆（见 docs/实时语音-方案.md §3 第一步）：");
    println!("      ① enable_thinking:false 对**文字**对话的影响");
    println!("      ② 流水线：一出**第一句完整**就交 TTS（⛔ 不等全篇）");
    println!("   ⚠️ 这里量的是**上界**（优化后的最好情况），⛔ 不是「已经这么做了」。\n");

    let mut v = Verdict::new("⑥ 丙：HTTP 那条的两个杠杆");
    let model = std::env::var("LLM_MODEL").unwrap_or_else(|_| "qwen3.8-flash".to_string());
    let ask = "用两句话介绍一下你自己";
    println!("   模型 {model} · 同一个问题：「{ask}」\n");

    // ── ① 现状（不关思考）vs 关掉思考 ──
    let a = stream_reply(ctx, "①A 现状（不关思考）", &chat_body(&model, ask, None));
    let b = stream_reply(ctx, "①B enable_thinking:false", &chat_body(&model, ask, Some(false)));
    println!();

    for (tag, s) in [("①A 不关思考", &a), ("①B 关思考", &b)] {
        if let Some(f) = s.first_ms {
            v.numbers.push((format!("{tag} · 首字（体感用这个）"), f));
            v.numbers.push((format!("{tag} · 整句"), s.total_ms));
        } else {
            v.notes.push(format!("⚠️ {tag} 没出话：{}", s.err.clone().unwrap_or_default()));
        }
    }
    if let (Some(fa), Some(fb)) = (a.first_ms, b.first_ms) {
        let saved = fa.saturating_sub(fb);
        v.notes.push(format!("⭐ 杠杆①：首字 **省了 {saved} ms**（{fa} → {fb}）"));
        // ⚠️ 质量**必须一起看** —— 省延时不能把话省没了（这条方案里写明了要看）
        v.notes.push(format!("   ⚠️ 质量自己看一眼：A「{}」", truncate(a.text.trim(), 80)));
        v.notes.push(format!("                        B「{}」", truncate(b.text.trim(), 80)));
    } else if a.err.as_deref().is_some_and(|e| e.contains("403")) {
        v.notes.push("⚠️ 这次量不了 —— 没额度（403）".into());
    }

    // ── ② 流水线：**第一句一出来就交 TTS** ──
    //    用 B 那次（⭐ 我们本来就该关思考），它没出话就退回 A
    let best = if b.first_sentence_ms.is_some() { &b } else { &a };
    let Some(first_sentence_ms) = best.first_sentence_ms else {
        v.notes.push("⚠️ 第一句都没攒出来（模型那边的问题）⇒ 流水线量不了".into());
        return v;
    };

    let sent = best.first_sentence.clone();
    match tts_once(ctx, &sent) {
        Ok((g, dl, n)) => {
            let total = first_sentence_ms + g + dl;
            v.numbers.push(("② 流水线 · 第一句的 TTS 生成".to_string(), g));
            v.numbers.push(("② 流水线 · 第一句的音频下载".to_string(), dl));
            v.headline =
                Some((format!("② 流水线体感（第一句 {first_sentence_ms} + TTS {g} + 下载 {dl}）"), total));
            v.got = true;
            v.notes.push(format!("   ⭐ 第一句是「{}」（音频 {n} 字节）", truncate(&sent, 40)));

            // 对照：**现状**（等整篇说完才交 TTS）
            let whole = best.text.trim().to_string();
            match tts_once(ctx, &whole) {
                Ok((g2, dl2, _)) => {
                    let now_total = best.total_ms + g2 + dl2;
                    v.notes.push(format!(
                        "⭐ 对照「现状」：整句 {} + TTS {g2} + 下载 {dl2} = **{now_total} ms**",
                        best.total_ms
                    ));
                    v.notes.push(format!(
                        "⭐ 杠杆②：**省了 {} ms**（{now_total} → {total}）—— 这就是「一出第一句就交 TTS」换来的",
                        now_total.saturating_sub(total)
                    ));
                    v.notes.push(
                        "   （对照那条也是真量的 —— 拿**整篇回复**去打 TTS，⛔ 不是拿现成数凑）".to_string(),
                    );
                }
                Err(why) => v.notes.push(format!("⚠️ 对照那条的 TTS 没过：{why}")),
            }
        }
        Err(why) => v.notes.push(format!("⚠️ 第一句的 TTS 没过：{why}")),
    }
    v
}

// ═══════════════ ⭐⭐ 「甲」第一步：验 `openssl s_client` 这条**隧道** ═══════════════
//
// 见 `docs/实时语音-方案.md` §3 第二步。⭐ 这一步**⛔ 不写 realtime 协议** ——
// 只验"管子通不通"：**写一个帧进去、把一个帧读回来**。
// 不通的话，甲这条路直接判死，省掉后面那一整套会话状态机。
//
// ## 为什么要另起一炉（不用 `Ctx::post`）
//
// `Ctx::post` 走的是 **HTTP/1.1 一问一答**（curl）。而这里要的是：
// **一条长连接上双向收发**，而且服务端会**主动推**东西（`session.created`）。
// ⇒ 得自己起 `openssl s_client` 当 TLS 隧道，两头挂管道。
//
// ⚠️ 要专门验的**边界**（方案 §3 列的三条）：
// 1. 帧很长（几千字节）时 `s_client` 会不会**缓冲住不放**？
// 2. **对方不发东西**时会怎样（⛔ 不许把整个程序挂住）？
// 3. 收尾干不干净（子进程能不能利索地杀掉）？

/// RFC 6455 §5.3：**客户端 → 服务端**的帧**必须掩码**。
///
/// ⚠️ 掩码**不是为了保密**（§5.3 原话：是防"代理被缓存投毒"）——
///    所以这里用**固定的键**也合法。⭐ 但让它**随长度变**，免得撞上服务端什么怪异校验。
fn ws_frame(opcode: u8, payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x80 | opcode]; // FIN = 1
    let len = payload.len();
    if len < 126 {
        out.push(0x80 | len as u8);
    } else if len < 65_536 {
        out.push(0x80 | 126);
        out.extend_from_slice(&(len as u16).to_be_bytes());
    } else {
        out.push(0x80 | 127);
        out.extend_from_slice(&(len as u64).to_be_bytes());
    }
    let key = [0x1f, (len & 0xff) as u8, 0x3d, ((len >> 8) & 0xff) as u8];
    out.extend_from_slice(&key);
    for (i, b) in payload.iter().enumerate() {
        out.push(b ^ key[i % 4]);
    }
    out
}

/// 一个收下来的帧（⭐ 只够这一步用：⛔ 不解分片续帧那套）。
struct Frame {
    opcode: u8,
    payload: Vec<u8>,
}

impl Frame {
    /// 从攒下来的字节流里试着取一个**完整**帧；不够长就 `None`（⚠️ 不丢数据）。
    fn take(buf: &mut Vec<u8>) -> Option<Frame> {
        let total = frame_len(buf)?;
        if buf.len() < total {
            return None;
        }
        let opcode = buf[0] & 0x0f;
        let masked = buf[1] & 0x80 != 0;
        // ⚠️ 服务端**不该**掩码（RFC：服务端 → 客户端的帧不许掩码）——
        //    真收到掩码帧就照规矩留 4 字节键，并且**如实说出来**（那是个异常信号）
        let head = if masked {
            if buf[1] & 0x7f == 126 {
                8
            } else if buf[1] & 0x7f == 127 {
                14
            } else {
                6
            }
        } else if buf[1] & 0x7f == 126 {
            4
        } else if buf[1] & 0x7f == 127 {
            10
        } else {
            2
        };
        let payload = buf[head..total].to_vec();
        buf.drain(..total);
        Some(Frame { opcode, payload })
    }

    fn is_text(&self) -> bool {
        self.opcode == 0x1
    }
    fn is_ping(&self) -> bool {
        self.opcode == 0x9
    }
    /// 帧里那种 `{"type":"…"}` 的**事件名**（读不出来就说读不出来）。
    fn event_type(&self) -> String {
        brain_device::json::parse(&String::from_utf8_lossy(&self.payload))
            .ok()
            .and_then(|v| v.get("type").and_then(Json::as_str).map(str::to_string))
            .unwrap_or_else(|| format!("（非 JSON / 没有 type；前 60 字节：{}）", truncate(&String::from_utf8_lossy(&self.payload), 60)))
    }
}

/// 缓冲区里**是否有完整的一帧**（⭐ 和 [`Frame::take`] 用同一套长度规则）。
fn frame_len(buf: &[u8]) -> Option<usize> {
    if buf.len() < 2 {
        return None;
    }
    let masked = buf[1] & 0x80 != 0;
    let base = buf[1] & 0x7f;
    let (len, at) = if base == 126 {
        if buf.len() < 4 {
            return None;
        }
        (u16::from_be_bytes([buf[2], buf[3]]) as usize, 4)
    } else if base == 127 {
        if buf.len() < 10 {
            return None;
        }
        let mut b8 = [0u8; 8];
        b8.copy_from_slice(&buf[2..10]);
        (u64::from_be_bytes(b8) as usize, 10)
    } else {
        (base as usize, 2)
    };
    Some(at + if masked { 4 } else { 0 } + len)
}

// ⚠️ 原来这儿有个 `pump`（"把窗口等满再算时间"）—— 🧪 它量的时间戳是假数，
//    已经换成下面的 [`pump_until`]（一到就停）。

/// 一边收、一边**瞄**：`cond` 一成立就立刻停，返回**到那一刻**的毫秒数。
///
/// ⚠️⚠️ 为什么不能用 `pump` + 事后算时间 —— 🧪 **第一版就是这么量错的**：
///    `pump` 会**把整个窗口等满**，于是"首包耗时"量出来永远正好等于窗口长度（1500 ms）。
///    那是个**看着像结论的假数**（同 `cmemory/01` 那条"检查器自己会撒谎"）。
fn pump_until(
    rx: &std::sync::mpsc::Receiver<Vec<u8>>,
    buf: &mut Vec<u8>,
    ms: u64,
    cond: impl Fn(&[u8]) -> bool,
) -> Option<u128> {
    let started = Instant::now();
    let deadline = started + std::time::Duration::from_millis(ms);
    loop {
        if cond(buf) {
            return Some(started.elapsed().as_millis());
        }
        let left = deadline.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return None;
        }
        // ⚠️ 一小口一小口地等 —— 这样"它回来了"能在 25 ms 的粒度上看出来
        let slice = left.min(std::time::Duration::from_millis(25));
        if let Ok(chunk) = rx.recv_timeout(slice) {
            buf.extend_from_slice(&chunk);
        }
    }
}

/// ⭐⭐ 「甲」第一步：**只验隧道**（⛔ 不写 realtime 协议）。
fn measure_ws_tunnel(ctx: &Ctx) -> Verdict {
    println!("═══ ⑦「甲」第一步：openssl s_client 这条隧道通不通 ═══");
    println!("   ⛔ 不写 realtime 协议 —— 只验：**写一个帧进去、把一个帧读回来**\n");

    let mut v = Verdict::new("⑦ 甲第一步：WS 隧道（s_client 当管子）");

    // ── 端点：把 WS 的 host / path 从 base 推出来 ──
    let host = ctx
        .base
        .trim_start_matches("https://")
        .trim_start_matches("http://")
        .split('/')
        .next()
        .unwrap_or("")
        .to_string();
    if host.is_empty() {
        v.notes.push("⚠️ 从 LLM_BASE_URL 里推不出 host ⇒ 跳过".into());
        return v;
    }
    let model = std::env::var("WS_MODEL").unwrap_or_else(|_| "qwen3.8-omni-flash-realtime".to_string());
    let path = format!("/api-ws/v1/realtime?model={model}");
    println!("   host {host} · path {path}\n");

    // ── 起隧道 ──
    // ⚠️ `-quiet`：不打会话信息（那会污染 stdout 上我们真正要读的字节）；
    //    OpenSSL 3 里它**同时**打开 `-ign_eof`（stdin 关了也继续读）——
    //    ⭐ 对我们正合适：写完就不关，等着读。
    // ⛔ key **不进 argv**（走环境变量传给它？不行 —— openssl 没有那种选项）⇒
    //    key 写在**握手请求体**里、从 **stdin** 进去（ps 看不见 ✓）。
    let mut child = match std::process::Command::new("openssl")
        .args(["s_client", "-connect", &format!("{host}:443"), "-servername", &host, "-quiet", "-ign_eof"])
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
    {
        Ok(c) => c,
        Err(e) => {
            v.notes.push(format!("⚠️ 起不了 openssl：{e}"));
            return v;
        }
    };

    // 读侧：一个线程把 stdout **连续**往通道里送（⭐ 这样"对方不发东西"也不会把我们挂住）
    let (tx, rx) = std::sync::mpsc::channel::<Vec<u8>>();
    let stdout = child.stdout.take().expect("stdout 管道");
    std::thread::spawn(move || {
        use std::io::Read;
        let mut r = stdout;
        let mut chunk = [0u8; 4096];
        loop {
            match r.read(&mut chunk) {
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

    // 写侧：握手用**RFC 6455 的示例 key** —— ⭐ 这样 `Sec-WebSocket-Accept`
      // 有个**已知向量**可以对（`s3pPLMBiTxaQ9kYGzzhZRbK+xOo=`）
    let rfc_key = "dGhlIHNhbXBsZSBub25jZQ==";
    let req = format!(
        "GET {path} HTTP/1.1\r\nHost: {host}\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\
         Sec-WebSocket-Key: {rfc_key}\r\nSec-WebSocket-Version: 13\r\n\
         Authorization: Bearer {}\r\n\r\n",
        ctx.key
    );
    {
        use std::io::Write;
        let stdin = child.stdin.as_mut().expect("stdin 管道");
        if let Err(e) = stdin.write_all(req.as_bytes()) {
            v.notes.push(format!("⚠️ 握手写不进去：{e}"));
            let _ = child.kill();
            return v;
        }
        let _ = stdin.flush();
    }

    // ── ① 读握手响应（⭐ 一到就停，"首包"才量得准）──
    let mut buf: Vec<u8> = Vec::new();
    let head_at = pump_until(&rx, &mut buf, 1500, |b| b.windows(4).any(|w| w == b"\r\n\r\n"));
    let Some(head_at) = head_at else {
        v.notes.push(format!(
            "⛔ 1.5 s 内没收到完整的握手响应（收到 {} 字节）—— ⚠️ 隧道这一层就没通",
            buf.len()
        ));
        let _ = child.kill();
        return v;
    };
    let head_end = buf.windows(4).position(|w| w == b"\r\n\r\n").expect("上面刚确认过");
    let head = String::from_utf8_lossy(&buf[..head_end]).to_string();
    let status = head.lines().next().unwrap_or("").to_string();
    println!("   ← {status}（{head_at} ms）");
    for line in head.lines().skip(1).take(4) {
        println!("   ← {line}");
    }
    v.numbers.push(("① 握手 101（首包）".to_string(), head_at));
    v.notes.push(format!("⭐ 握手：{status}"));

    if !status.contains("101") {
        // ⚠️ 不是 101 ⇒ 服务端原话要带上（401 是 key，403 是没额度/没开通，404 是路径）
        v.notes.push(format!("⛔ 不是 101 ⇒ 这条路按这个形状走不通。原话：{}", truncate(&head, 300)));
        let _ = child.kill();
        return v;
    }
    // ⭐ 对**已知向量**（RFC 6455 §1.3 那个例子：key 是 `dGhlIHNhbXBsZSBub25jZQ==` ⇒ accept 应该是下面这个）
    // ⚠️ 常量**小写写**：比较时把响应也转小写 ⇒ 不用逐字对大小写
    // 🧪 第一版这里把向量抄错了（少了一个 `t`）⇒ 明明对上了却报"对不上"。
    //    ⭐ 假红比漏红更缠人 —— 它让人去查一个不存在的问题。判据的**常量**也要当真东西核一遍。
    const RFC_VECTOR: &str = "s3pplmbitxaq9kygzzhzrbk+xoo=";
    let accept_ok = head.to_ascii_lowercase().contains(RFC_VECTOR);
    v.notes.push(format!(
        "{} `Sec-WebSocket-Accept` 和 RFC 的已知向量**{}**（说明这真是按 RFC 6455 握的手）",
        if accept_ok { "✅" } else { "⚠️" },
        if accept_ok { "对上了" } else { "对不上 —— ⚠️ 要么服务端不按 RFC，要么中间有东西" }
    ));
    if !accept_ok {
        let got: String = head
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("sec-websocket-accept"))
            .unwrap_or("（响应里没有这一行）")
            .to_string();
        v.notes.push(format!("     实际是：{got}"));
    }

    // 握手的头之后可能**紧跟**着第一个帧 ⇒ 剩下的字节留在 `buf` 里
    buf.drain(..head_end + 4);

    // ── ② 读服务端推来的帧（`session.created`）──
    let mut frames_read = 0usize;
    let mut session_created = false;
    for _ in 0..2 {
        if Frame::take(&mut buf).is_none() {
            // ⭐ 一有整帧就停（⛔ 不把窗口等满 —— 那样时间戳没意义）
            let _ = pump_until(&rx, &mut buf, 1500, |b| frame_len(b).is_some_and(|n| b.len() >= n));
        }
        let Some(f) = Frame::take(&mut buf) else { break };
        frames_read += 1;
        let ev = f.event_type();
        println!(
            "   ← 帧 #{}：opcode {:#x}（{}）· {} 字节 · type={ev}",
            frames_read,
            f.opcode,
            if f.is_text() { "文本" } else { "⚠️ 不是文本帧" },
            f.payload.len()
        );
        if f.is_ping() {
            // ⚠️ 收到 Ping **必须回 Pong**（否则对面的心跳会把我们掐了）
            let pong = ws_frame(0xA, &f.payload);
            if let Some(stdin) = child.stdin.as_mut() {
                use std::io::Write as _;
                let _ = stdin.write_all(&pong);
            }
            println!("   → 回了 Pong（RFC：收到 Ping 必须回）");
        }
        if ev.contains("session.created") {
            session_created = true;
            // ⭐ 顺手把服务端**自己说的**那些配置抄下来（方案 §1.3 就是靠它定的）
            let text = String::from_utf8_lossy(&f.payload);
            let has_vad = text.contains("server_vad");
            let has_pcm = text.contains("\"pcm\"");
            let has_asr = text.contains("input_audio_transcription");
            v.notes.push(format!(
                "   ⭐ 它自己说的：VAD={} · 裸 PCM={} · 自带字幕={}",
                if has_vad { "✅有" } else { "⚠️没看到" },
                if has_pcm { "✅" } else { "⚠️没看到" },
                if has_asr { "✅" } else { "⚠️没看到" }
            ));
        }
    }
    if frames_read == 0 {
        v.notes.push("⛔ 握手过了，但**一个帧都没读回来** —— ⚠️ 隧道单向？".into());
        let _ = child.kill();
        return v;
    }
    let _ = session_created;

    // ── ③ 写一个帧进去，看它认不认 ──
    // ⚠️ 用的是**协议里真有的**一条：`session.update`（只改音色，⛔ 不碰音频）
    let update = r#"{"type":"session.update","session":{"voice":"Tina"}}"#;
    let frame = ws_frame(0x1, update.as_bytes());
    {
        use std::io::Write as _;
        let stdin = child.stdin.as_mut().expect("stdin");
        let ok = stdin.write_all(&frame).and_then(|_| stdin.flush());
        match ok {
            Ok(()) => println!("   → 写了 session.update（{} 字节帧）", frame.len()),
            Err(e) => {
                v.notes.push(format!("⛔ 帧写不进去：{e}"));
                let _ = child.kill();
                return v;
            }
        }
    }
    let t_write = pump_until(&rx, &mut buf, 1500, |b| frame_len(b).is_some_and(|n| b.len() >= n));
    match Frame::take(&mut buf) {
        Some(f) => {
            let ev = f.event_type();
            if let Some(ms) = t_write {
                v.numbers.push(("③ 写一个帧 → 读回一个帧".to_string(), ms));
            }
            v.notes.push(format!("⭐ 写帧之后回来的：type={ev}（✅ **双向通了**）"));
            v.got = true;
        }
        None => {
            v.notes.push("⚠️ 写了帧，1.5 s 内**什么都没回来** —— ⚠️ 单向可读、写进去没人理".into());
        }
    }

    // ── ④ 边界：**几 KB 的大帧**会不会被 `s_client` 缓冲住 ──
    //    方案 §3 点名要验的一条。用一条**合法**的 `session.update` 塞 8 KB 说明文字。
    let big_text = "这是一句用来把帧撑大的说明，反复说：".repeat(300); // ≈ 8 KB
    let big = brain_device::json::write(&Json::obj(vec![
        ("type", Json::str("session.update")),
        ("session", Json::obj(vec![("instructions", Json::str(&big_text))])),
    ]));
    let frame = ws_frame(0x1, big.as_bytes());
    {
        use std::io::Write as _;
        let stdin = child.stdin.as_mut().expect("stdin");
        if stdin.write_all(&frame).and_then(|_| stdin.flush()).is_err() {
            v.notes.push("⛔ 大帧写不进去".into());
        } else {
            println!("   → 写了一个 **{} 字节**的大帧（≈8 KB 文字）", frame.len());
        }
    }
    let t_big = pump_until(&rx, &mut buf, 2000, |b| frame_len(b).is_some_and(|n| b.len() >= n));
    match Frame::take(&mut buf) {
        // ⚠️ 回 `session.updated` 是成功；回 `error` **也**算"帧到了"（它读到了才可能报错）
        //    ⇒ 这条判据要的是"**大帧没被缓冲住**"，⛔ 不是"服务端喜欢我这条"
        Some(f) => {
            let ev = f.event_type();
            v.notes.push(format!(
                "⭐ 大帧（{} 字节）：{} 内有回应（type={ev}）⇒ ⚠️ **没被卡住**",
                frame.len(),
                ms(t_big)
            ));
        }
        None => v.notes.push(format!(
            "⚠️ 大帧（{} 字节）发出去 2 s **没有回应** ⇒ ⚠️ 可能就是方案里担心的「缓冲住不放」",
            frame.len()
        )),
    }

    // ── ⑤ 收尾：子进程利不利索 ──
    let t_kill = Instant::now();
    let _ = child.kill();
    let _ = child.wait();
    v.notes.push(format!("⭐ 收尾：杀子进程 + wait {} ms（✅ 没有僵尸）", t_kill.elapsed().as_millis()));
    v
}
