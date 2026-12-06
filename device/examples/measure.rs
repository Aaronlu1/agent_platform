//! ⭐ **量三个数** —— 决定「语音那条路走甲（一站式）还是走乙（拼装式）」。
//!
//! ```text
//! measure image     ① omni 走 HTTP 带图片：几种传法哪个通
//! measure tts       ② TTS 走 HTTP 出不出音频：几种端点形状哪个通
//! measure latency   ③ 拼装式的端到端延时（omni 出文本 + TTS 出语音）
//! measure all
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

use brain_core::port::{Llm, Msg};
use brain_device::b64;
use brain_device::llm_http::Transport;
use brain_device::{CurlTransport, LlmHttp};

/// 响应体最多留这么多（够看清是什么，⛔ 不把一坨音频打进终端）。
const SNIPPET_MAX: usize = 700;

/// 1×1 的 GIF。
/// ⚠️ **用之前会自检**（解码 + 看魔数）—— 手抄错一个字符的话，
///    症状会是"模型说看不到图"，而**没人会怀疑到那串 base64 头上**。
const TINY_GIF_B64: &str = "R0lGODlhAQABAIAAAAAAAP///yH5BAEAAAAALAAAAAABAAEAAAIBRAA7";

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
        "all" => {
            verdicts.push(measure_image(&ctx));
            verdicts.push(measure_tts(&ctx));
            verdicts.push(measure_latency(&ctx));
        }
        other => {
            eprintln!("⛔ 不认识的子命令 {other}（可选：image / tts / latency / all）");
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
        let body = self.body.trim();
        if !body.is_empty() {
            s.push_str(&format!("   原样回来的前 {SNIPPET_MAX} 字节：\n"));
            for line in body.lines().take(6) {
                s.push_str(&format!("     {}\n", truncate(line, 300)));
            }
        }
        s
    }
}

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
    println!("═══ ① omni 走 HTTP 带图片 ═══");

    // ⚠️ 先自检那张内置图 —— 抄错一个字符的话，
    //    症状会是"模型说看不到图"，而没人会怀疑到那串 base64 头上。
    match b64::decode(TINY_GIF_B64) {
        Ok(bytes) if bytes.starts_with(b"GIF8") => {}
        Ok(bytes) => {
            println!("   ⛔ 内置图片不对劲（长度 {}，头 {:?}）—— 先修它再量", bytes.len(), &bytes[..4.min(bytes.len())]);
            let mut v = Verdict::new("① 图片输入（HTTP）");
            v.notes.push("⛔ 内置那张图坏了 —— 先修它，不然量出来的失败说明不了任何事".into());
            return v;
        }
        Err(why) => {
            println!("   ⛔ 内置图片解不开：{why}");
            let mut v = Verdict::new("① 图片输入（HTTP）");
            v.notes.push(format!("⛔ 内置图片解不开：{why}"));
            return v;
        }
    }
    let data_uri = format!("data:image/gif;base64,{TINY_GIF_B64}");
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

    let mut v = Verdict::new("① 图片输入（HTTP）");
    v.got = [&control, &a, &b].iter().any(|p| p.err.is_none());

    if !v.got {
        if control.is_no_quota() {
            v.notes.push("⚠️ 连**对照组**都没额度 ⇒ 图片那两条的失败**说明不了**传法对错".into());
        }
        if a.is_no_such_model() || b.is_no_such_model() {
            v.notes.push("⚠️ 出现 model_not_found ⇒ 模型名不对".into());
        }
    } else {
        v.notes.push("⭐ 有传法通了 —— 看上面哪一条的 err 是空的".into());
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

    // B · 走 chat/completions，要 audio 模态
    let b = ctx.post(
        "B · POST /chat/completions + modalities:[audio]（OpenAI 音频输出形状）",
        &ctx.url("/chat/completions"),
        &format!(
            r#"{{"model":"{model}","modalities":["audio"],"audio":{{"voice":"Cherry","format":"wav"}},"messages":[{{"role":"user","content":"你好，我是小小白。"}}]}}"#
        ),
    );
    println!("{}", b.render());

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

    let probes = [&a, &b, &c, &d];
    let mut v = Verdict::new("② TTS（HTTP）");
    v.got = probes.iter().any(|p| p.err.is_none());

    // ⭐⭐ **没额度也能出的那条结论**：404 的候选可以直接划掉。
    //     🧪 2026-12-06 实测：`/audio/speech` 回 404 ⇒ TTS **不走** OpenAI 那个端点。
    let ruled_out: Vec<&str> = probes.iter().filter(|p| p.endpoint_missing()).map(|p| p.label).collect();
    if !ruled_out.is_empty() {
        v.got = true; // ⭐ 有结论就是量到了
        v.notes.push("⭐ **已经能划掉的**（404，端点根本不存在，不用等额度）：".into());
        for r in ruled_out {
            v.notes.push(format!("     · {r}"));
        }
        v.notes.push("   ⇒ ⭐ TTS **不是**走 OpenAI 的 /audio/speech —— 剩下要验的是另外两条".into());
    }

    if !v.got {
        if probes.iter().any(|p| p.is_no_quota()) {
            v.notes.push("⚠️ 全是 Unpurchased ⇒ **形状对不对还没轮到验**".into());
        }
    } else if let Some(hit) = probes.iter().find(|p| p.err.is_none()) {
        v.notes.push(format!("⭐ 通的是：{}", hit.label));
        if hit.looks_like_audio() {
            v.notes.push("⭐ 而且响应里像是有音频字节 —— 用 device::b64::decode 解出来就是 wav".into());
        }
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

impl<T: brain_device::llm_http::Transport> brain_device::llm_http::Transport for Timed<T> {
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
}

fn measure_latency(ctx: &Ctx) -> Verdict {
    println!("═══ ③ 拼装式端到端延时 ═══");
    println!("⚠️ 只量**拼装式那一半**（模型出文本 + TTS 出语音）。");
    println!("   ⛔ realtime 那一半要 WebSocket + 一整套会话协议，**不是加个用例的事**。");
    println!("   ⭐ 但拼装这一半给出的是**上界** —— 它够快的话，realtime 那套复杂度就不必上。\n");

    let mut v = Verdict::new("③ 拼装式端到端延时（上界）");
    let mut first_hop: Option<(u128, u128)> = None; // (首字, 整句)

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
            first_hop = Some((first, total));
        }
        Err(why) => {
            if why.contains("Unpurchased") {
                v.notes.push("⚠️ 第一跳就没额度 —— 延时量不了".into());
            } else {
                v.notes.push(format!("⛔ 第一跳出错：{}", truncate(&why, 200)));
            }
        }
    }

    // ── 第二跳：TTS 出声 ──
    let mut tts_ms: Option<u128> = None;
    if first_hop.is_some() {
        let b = ctx.post(
            "第二跳 · TTS 出声（整段）",
            &ctx.url("/audio/speech"),
            r#"{"model":"qwen3-tts-flash","input":"你好，我是小小白，一个会走路的桌面机器人。","voice":"Cherry","response_format":"wav"}"#,
        );
        println!("{}", b.render());
        if b.err.is_some() {
            v.notes.push("⚠️ 第二跳没过 —— ⭐ 等 ② 把 TTS 端点验通了再量这一半".into());
        } else {
            v.numbers.push(("第二跳 · TTS 出声（整段）".to_string(), b.elapsed_ms));
            tts_ms = Some(b.elapsed_ms);
        }
    }

    // ⭐ 只有**两跳都成了**才算真量到；合计由这里明确指定（⛔ 不是把上面几个数一锅加）
    if let (Some((first, total)), Some(tts)) = (first_hop, tts_ms) {
        v.got = true;
        v.headline = Some(("体感端到端（第一跳首字 + 第二跳整段）".to_string(), first + tts));
        v.notes.push(format!("（另一个上界：第一跳整句 {total} + TTS {tts} = {} ms）", total + tts));
        v.notes.push("⭐ 拿这个数去跟 `omni-realtime` 全包比 —— 比它快就没必要上 WebSocket 那套".into());
    }

    v
}
