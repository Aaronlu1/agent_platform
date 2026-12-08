//! **网页那一块** —— 这一版网页的 HTML / CSS / JS + 那几条表单路由。
//!
//! # ⭐⭐ 这一刀是为了回答一个问题
//!
//! > **`services/agentd` 是不是移植件？**
//!
//! 判据（机械的、现在就能跑）：
//!
//! ```text
//! cargo build -p agentd --no-default-features     ← 把这一块整个拿掉
//! ```
//!
//! - **编得过，而且剩下的还是个能用的 HTTP 大脑** ⇒ ⭐ 那"剩下的"（[`crate::app`]）
//!   **就是**移植件 —— SuperDuck 搬它，⛔ 不搬这里
//! - **编不过 / 剩下的不能用** ⇒ 说明**业务逻辑混进 UI 了**，得先解纠缠
//!
//! # ⛔ 这里**不许**有一点大脑逻辑
//!
//! 翻一遍这个文件，你该只看到：HTML 字符串 · 表单字段的读取 · 把
//! [`App`] 那几个方法的结果摆成页面。
//! ⭐ **一旦这里出现"判断该不该这么做"的代码，就说明切错了。**
//!
//! # ⚠️ 这里唯一一处 JS
//!
//! [`MIC_HTML`] 里的录音那段 —— 浏览器录音**没有 HTML-only 的做法**
//! （`getUserMedia` / `AudioContext` 只能在 JS 里调）。⛔ 不是"为了好看"引的。

use brain_core::port::{Body, Llm, Notebook, Role};

use crate::app::{intent_text, App};
use crate::http::{form_get, html_escape, url_encode, Request, Response};

/// 页面上最多显示多少条历史（[`App`] 自己留着全部，这里只是别把页面撑爆）。
const SHOW_LAST: usize = 40;

/// ⭐ 这一版网页认领的那几条路由。
///
/// ⚠️ 认领了就由这里出响应；⛔ 认不领就交还给 [`App::handle`]（那边是 JSON 面）。
pub fn handles(req: &Request) -> bool {
    matches!(
        (req.method.as_str(), req.path.as_str()),
        ("GET", "/") | ("POST", "/chat") | ("POST", "/learn")
    )
}

/// 出一份响应。⚠️ 调用方先问过 [`handles`]。
pub fn handle<L: Llm, B: Body, N: Notebook>(app: &App<L, B, N>, req: &Request) -> Response {
    match (req.method.as_str(), req.path.as_str()) {
        ("GET", "/") => page(app, None),
        ("POST", "/chat") => chat_form(app, req),
        ("POST", "/learn") => learn_form(app, req),
        _ => Response::not_found(),
    }
}

// ─────────────────────── 那两条表单路由 ───────────────────────

fn chat_form<L: Llm, B: Body, N: Notebook>(app: &App<L, B, N>, req: &Request) -> Response {
    let Some(text) = form_get(&req.body, "message") else {
        return Response::text(400, "缺少 message 字段\n");
    };
    // 空提交当"刷新页面"，⛔ 不拿一个空消息去打模型（白花钱）
    if text.trim().is_empty() {
        return page(app, None);
    }
    match app.say(&text) {
        Ok(_) => page(app, None),
        Err(why) => page(app, Some((true, why))),
    }
}

fn learn_form<L: Llm, B: Body, N: Notebook>(app: &App<L, B, N>, req: &Request) -> Response {
    let title = form_get(&req.body, "title").unwrap_or_default();
    let text = form_get(&req.body, "text").unwrap_or_default();
    // ⭐ 逻辑全在 `App::learn` 里 —— 这里只负责"把表单字段读出来、把结果摆成页面"
    match app.learn(&title, &text) {
        Ok((m, d)) => {
            let t = if title.trim().is_empty() { "（没标题）".to_string() } else { title.trim().to_string() };
            page(app, Some((false, format!("喂进去了：《{t}》—— 现在知识库 {d} 篇、记忆 {m} 条"))))
        }
        Err(why) => page(app, Some((true, format!("没喂进去：{why}")))),
    }
}

// ─────────────────────── 页面 ───────────────────────

/// `flash` = `(是不是坏消息, 话)` —— 干完一件事回来说一句。
pub fn page<L: Llm, B: Body, N: Notebook>(app: &App<L, B, N>, flash: Option<(bool, String)>) -> Response {
    let mut log = String::new();
    let history = app.transcript();
    let start = history.len().saturating_sub(SHOW_LAST);
    for (role, text) in &history[start..] {
        // ⚠️ ⛔ **不写死「小小白」** —— 名字从**人格**取（换了身体它会改名）。
        //    🧪 同一类毛病在终端那边也有一处（已修）：一个场景 = 一份人格 + 一份目录。
        let (who, class) = match role {
            Role::User => ("你", "me"),
            _ => (app.name(), "bot"),
        };
        // ⭐ 能念出来的，气泡里放个播放器。
        //    ⛔ **没有一行 JS** —— `<audio controls>` 就是浏览器原生的按钮。
        //    ⭐ 而 `preload="none"` 意味着**点了才去合成** —— 合成要花钱，
        //      不该一打开页面就把每句都念一遍。
        let audio = if app.has_voice() && *role == Role::Assistant {
            // ⚠️ 那句文本要**编过**才能进 URL（不编的话 `&` `#` 会把 URL 截断）
            format!("<audio controls preload=\"none\" src=\"/say?t={}\"></audio>", url_encode(text.trim()))
        } else {
            String::new()
        };
        log.push_str(&format!(
            "<div class=\"m {class}\"><span class=\"who\">{}</span>{}{audio}</div>",
            html_escape(who),
            html_escape(text)
        ));
    }
    if log.is_empty() {
        log.push_str("<div class=\"empty\">还没说过话。说一句试试。</div>");
    }

    // 上一轮它到底做了什么 —— "嘴上说了" 和 "真的下发了" 是两回事
    let mut did = String::new();
    if let Some(r) = app.last_report() {
        for i in &r.intents {
            did.push_str(&format!("<div class=\"did\">⭐ 下发给小脑：{}</div>", html_escape(&intent_text(i))));
        }
        for x in &r.refused {
            did.push_str(&format!("<div class=\"no\">⛔ 被拒：{}</div>", html_escape(x)));
        }
    }

    let flash_html = match flash {
        Some((true, msg)) => format!("<div class=\"err\">⛔ {}</div>", html_escape(&msg)),
        Some((false, msg)) => format!("<div class=\"ok\">✅ {}</div>", html_escape(&msg)),
        None => String::new(),
    };

    // ⭐ 笔记本的条数 + 喂资料的口子（⚠️ 它是"教资料"，不是"说一句话"）
    let (m, d) = app.stats();
    let learn = format!(
        "<details class=\"learn\"><summary>📚 教它一份资料（现在知识库 {d} 篇 · 记忆 {m} 条）</summary>\
         <form method=\"post\" action=\"/learn\">\
         <input name=\"title\" placeholder=\"标题（不填也行）\">\
         <textarea name=\"text\" rows=\"5\" placeholder=\"把资料贴这儿 —— 它以后能用 recall 查到\"></textarea>\
         <button>喂进去</button>\
         </form>\
         <p class=\"hint\">⚠️ 短的一句事实（\"用户叫小明\"）不用放这儿 —— 直接跟它说，它会自己记。\
         这里放的是<b>长资料</b>。</p></details>"
    );

    // ⛔ **两条路都没配**就不给录音按钮 —— ⛔ 别给一个点了报错的按钮（同播放器那条）。
    //    ⭐ 配了就给按钮：**两条都配了给两个** —— 点哪个就走哪条（⛔ 不替用户决定走哪条）。
    let mic = if app.has_ear() || app.has_session() { mic_html(app.has_ear(), app.has_session()) } else { String::new() };

    // ⭐ 名字**逃逸过**再进 HTML —— ⚠️ 它现在是**场景给的数据**了（原来是个写死的字面量，
    //    所以没逃逸也没事；一旦变成变量，这条就是"用户输入拼进 HTML"那条规矩的同类）。
    // ⚠️ 用 `replace` 而**不是** `format!`：模板里满是 CSS 的 `{}`，走 format! 会被当占位符解析。
    let head = PAGE_HEAD.replace("{{NAME}}", &html_escape(app.name()));

    Response::html(
        200,
        format!("{head}{log}{PAGE_AFTER_LOG}{flash_html}{did}{learn}{PAGE_FORM}{mic}{PAGE_END}"),
    )
}

// ─────────────────────── 模板 ───────────────────────

const PAGE_HEAD: &str = r#"<!doctype html>
<html lang="zh"><head><meta charset="utf-8">
<meta name="viewport" content="width=device-width,initial-scale=1">
<title>{{NAME}} · 大脑</title>
<style>
:root{color-scheme:dark}
body{margin:0;padding:1rem;background:#0f1115;color:#e6e6e6;
     font:15px/1.6 system-ui,-apple-system,"Segoe UI","Noto Sans SC",sans-serif}
h1{font-size:1.05rem;margin:0 0 .25rem;font-weight:600}
.meta{color:#8b93a1;font-size:.8rem;margin:0 0 1rem}
.meta a{color:#6ea8fe}
.log{display:flex;flex-direction:column;gap:.5rem;margin-bottom:1rem}
.m{padding:.5rem .75rem;border-radius:.6rem;max-width:46rem;white-space:pre-wrap;word-break:break-word}
.me{background:#1d2430;align-self:flex-end}
.bot{background:#161a22;border:1px solid #232936}
.who{display:block;font-size:.72rem;color:#7d879a;margin-bottom:.15rem}
.empty,.did,.no,.err{color:#8b93a1;font-size:.82rem}
.ok{color:#8fd48f;font-size:.85rem;margin:.4rem 0}
audio{display:block;margin-top:.4rem;height:2rem;max-width:100%}
.microw{display:flex;align-items:center;gap:.6rem;margin-top:.5rem}
.mic{background:#2b3341}
.mic:disabled{opacity:.5;cursor:default}
.rtrow{display:flex;align-items:center;gap:.6rem;margin-top:.9rem}
#rtbtn{background:#7a2b2b}
#rtbtn:disabled{opacity:.5;cursor:default}
.rtlog{margin-top:.4rem;max-height:14rem;overflow:auto;font-size:.9rem;line-height:1.5;white-space:pre-wrap}
.did{color:#8fd48f}.no{color:#e0a35c}.err{color:#f08a8a;white-space:pre-wrap}
form{display:flex;gap:.5rem;max-width:46rem}
input{flex:1;padding:.6rem .75rem;border-radius:.5rem;border:1px solid #2b3341;
      background:#151a22;color:inherit;font:inherit}
button{padding:.6rem 1rem;border-radius:.5rem;border:0;background:#3b6ef0;color:#fff;font:inherit;cursor:pointer}
.learn{margin:1rem 0;max-width:46rem}
.learn summary{cursor:pointer;color:#8b93a1;font-size:.85rem}
.learn form{display:flex;flex-direction:column;gap:.4rem;margin-top:.5rem}
.learn textarea{padding:.6rem .75rem;border-radius:.5rem;border:1px solid #2b3341;
                background:#151a22;color:inherit;font:inherit;resize:vertical}
.learn button{align-self:flex-start}
.hint{color:#6f7787;font-size:.78rem;margin:.35rem 0 0}
</style></head><body>
<h1>{{NAME}}</h1>
<p class="meta">说一句，它会想、然后（能的话）动。 · <a href="/prompt">看它看到的提示词</a></p>
<div class="log">"#;

const PAGE_AFTER_LOG: &str = "</div>\n";

const PAGE_FORM: &str = r#"<form method="post" action="/chat" autocomplete="off">
  <input name="message" autofocus placeholder="说点什么…">
  <button>发送</button>
</form>
"#;

const PAGE_END: &str = "</body></html>\n";

/// ⭐ **录音那一块** —— ⛔ **配了哪条就给哪个控件**：点哪个走哪条（⭐ 不替用户决定走哪条）。
///
/// | 控件 | 形状 | 走哪条 |
/// |---|---|---|
/// | `🎤 说一句` | 按一下说一句 | `/listen` —— ⭐ **走大脑**（工具/记忆/人格都在） |
/// | `🎤 说一句（realtime）` | 按一下说一句 | `/talk` —— ⛔ 不经过大脑 |
/// | ⭐⭐ `🔴 连着聊（realtime）` | **开一次、一直聊** | `/talk/open`+`/feed`+`/events`+`/close` —— ⛔ 不经过大脑 · ⭐ **边灌边收、插话能打断** |
///
/// ⚠️ 前两个按钮上那两个 `data-` 是给下面那段 JS 读的：
///    `data-route` = 往哪儿发 · `data-rest` = 录完把标签还原成什么。
fn mic_html(ear: bool, realtime: bool) -> String {
    let mut b = String::new();
    if ear {
        b.push_str(
            "<button type=\"button\" class=\"mic\" data-route=\"listen\" data-rest=\"🎤 说一句\">🎤 说一句</button>\n",
        );
    }
    if realtime {
        b.push_str(
            "<button type=\"button\" class=\"mic\" data-route=\"talk\" data-rest=\"🎤 说一句（realtime）\">🎤 说一句（realtime）</button>\n",
        );
    }
    // ⚠️ 一个按钮都没配就**连那块壳子也别给**（⛔ 别在页面上留个空 div，看着像坏了）
    let one_shot = if b.is_empty() {
        String::new()
    } else {
        format!("<div class=\"microw\">{b}<span id=\"micnote\" class=\"hint\"></span></div>")
    };
    // ⭐⭐ **连着聊**那一块 —— ⚠️ 它和上面那几个按钮**不是一回事**：
    //    那几个是"按一下说一句"，这个是**开一次、一直聊**（⭐ 边灌边收、插话能打断）。
    //    ⚠️ 而且它**如实写着**"麦克风会一直开着"（⭐ 别让人点完才发现）
    let rt = if realtime {
        "<div class=\"rtrow\">\
         <button type=\"button\" id=\"rtbtn\">🔴 连着聊（realtime）</button>\
         <span id=\"rtnote\" class=\"hint\">⚠️ 点开就一直开着麦克风（再点一下停）</span>\
         </div>\
         <div id=\"rtlog\" class=\"rtlog\"></div>"
    } else {
        ""
    };
    format!("{one_shot}{rt}{MIC_JS}")
}

/// ⭐ **录音那段 JS**（这个文件里唯一一处 JS —— 两个按钮共用它）。
///
/// ## ⚠️ 为什么必须有 JS
///
/// 浏览器录音**没有 HTML-only 的做法**：`getUserMedia` 和 `AudioContext`
/// 只能在 JS 里调。⛔ 不是"为了好看"引的 JS（那正是我们一直拒绝的）。
///
/// ## ⭐ 它为什么发**裸 PCM**（⛔ 不是 `MediaRecorder` 的 webm）
///
/// | | 拿到什么 | 要不要转码 |
/// |---|---|---|
/// | `MediaRecorder` | webm/opus | ⚠️ 要 —— 而这台机器上**连 ffmpeg 都没有** |
/// | **`AudioContext`** | ⭐ **裸 PCM** | ⭐ **不要** —— 服务端套 44 字节的头就是 wav |
///
/// ⇒ 所以这里走第二条。🧪 那条路**闭环验过**（见 `device::wav` 和 `cmemory/03`）。
///
/// ## ⭐⭐ 两条路在这儿**分叉**（⛔ 不是"复制一份改了改"）
///
/// | | 发到 | 服务端拿它干什么 | 回来的东西 |
/// |---|---|---|---|
/// | **`listen`** | `/listen` | ⭐ **走大脑**（ASR → 想 → 工具/记忆/人格） | 它听到的 + 它要说的 → 页面**重新载入**（进历史） |
/// | **`talk`** | `/talk` | ⭐ **不走大脑**（那条会话自己一套） | 它听到的 + 它要说的 + **它自己那段声音**（就地放） |
///
/// ⚠️ 第二条**必须重采**：那条连接只认 **16 kHz**，而浏览器的 `AudioContext` 常是 48 kHz
///    ⇒ ⛔ 别把 48 kHz 硬灌进去（灌错了它的症状是"听成一堆乱的"，最难查）。
/// ⭐ 所以下面有个手写重采（同 `device/examples/realtime.rs` 那份：线性插值，⛔ 不是丢样本）。
///
/// ## ⚠️ 三个"我知道它不完美"的地方
///
/// - `createScriptProcessor` **已废弃**，但所有现役浏览器都还支持，
///   而且**不需要再加载一个 worklet 模块文件**。自家用够了。
/// - 录音**上限 30 秒** —— 再长请求体就太大了（而且说话也不用那么长）。
/// - ⚠️ `🔴 连着聊` 点开之后**麦克风是常开的**（⭐ 页面上如实写着这一点）——
///   ⛔ 这是宿主机上的演示；上板那条路另有要求（**按需唤醒**，见 `cmemory/11-当前焦点.md`）。
/// - ⚠️ **这一整块在这台机器上没法自动验**（没有 node、也没有浏览器）：
///   🧪 自动验到的是**它调的那些接口**（持续那一组真机跑过）；⭐ 那段 JS 只做过**机械的括号配平**。
///
/// ## ⭐⭐ `🔴 连着聊` 那一块（**"持续双向"就在这儿**）
///
/// ⚠️ 上面那几个按钮是"按一下说一句"（**一次一轮**，会话用完就关）；
///    这一块是**开一次、一直聊**：音频**一直**灌、事件**一直**收
///    ⇒ ⭐ 断句交给**服务端的 VAD**，你插话时**服务端**会把它打断（⛔ 你什么都不用按）。
///
/// | 节奏 | 多快 | 为什么这么定 |
/// |---|---|---|
/// | **喂** | 每 ~85 ms 一块 | `createScriptProcessor` 每块 4096 帧 · ⚠️ 上一块没回来就**丢掉**这一块（⛔ 不排队：排队会让声音越来越旧） |
/// | **收** | 每 ~120 ms 一次，`wait_ms=0` | ⭐ **只收已经来的** —— 服务端那条会话**同时还要喂**，⛔ 别叫它等（见 `App::talk_events` 那段） |
/// | **放** | 排着队放 | ⭐ 用 WebAudio 的**时间轴**排（⛔ 不是来一块放一块：那样块跟块之间会一顿一顿） |
///
/// ⚠️ "打断"具体怎么落地：新一轮的第一个 `Heard` 一到 ⇒ **立刻把上一段声音停掉** ——
///    ⭐ 这正是 `core::port::Session` 那条契约里写的"打断不用我们管，但要认得出来"。
const MIC_JS: &str = r#"<script>
(function () {
  // ⚠️ 下面这几个 `<span>`/`<div>` **配不配**由服务端定（比如只配了那条会话 ⇒ 就没有 `micnote`）
  //    ⇒ 拿不到就给个**哑对象**：⛔ 免得"写一行字"把整段脚本弄崩
  const note = document.getElementById('micnote') || {textContent: ''};
  const rtnote = document.getElementById('rtnote');
  const rtlog = document.getElementById('rtlog');
  const rtbtn = document.getElementById('rtbtn');
  const MAX_S = 30;
  const btns = Array.prototype.slice.call(document.querySelectorAll('.mic'));
  const noAudio = !navigator.mediaDevices || !window.AudioContext;
  // ⚠️ 往那块日志里写一律走 `textContent`（⛔ 别拼 innerHTML —— 那是注入的老路）
  function log(txt) {
    if (!rtlog) { return; }
    const d = document.createElement('div');
    d.textContent = txt;
    rtlog.appendChild(d);
    rtlog.scrollTop = rtlog.scrollHeight;
  }
  function setRt(txt) { if (rtnote) { rtnote.textContent = txt; } }
  // ⚠️ 先夹到 [-1,1] 再转（⛔ 不夹的话超范围的样本会绕回去，听感是"咔咔"）
  function toI16(samples) {
    const pcm = new Int16Array(samples.length);
    for (let i = 0; i < samples.length; i++) {
      const s = Math.max(-1, Math.min(1, samples[i]));
      pcm[i] = s < 0 ? s * 0x8000 : s * 0x7fff;
    }
    return pcm;
  }
  if (noAudio) {
    btns.forEach(b => { b.disabled = true; });
    if (rtbtn) { rtbtn.disabled = true; }
    note.textContent = '这个浏览器不支持录音';
    setRt('这个浏览器不支持录音');
    return;
  }
  let rec = null;
  btns.forEach(b => { b.onclick = () => { rec ? stop() : start(b); }; });
  async function start(b) {
    try {
      const stream = await navigator.mediaDevices.getUserMedia({audio: true});
      const ctx = new AudioContext();
      const proc = ctx.createScriptProcessor(4096, 1, 1);
      const chunks = [];
      proc.onaudioprocess = e => chunks.push(new Float32Array(e.inputBuffer.getChannelData(0)));
      const src = ctx.createMediaStreamSource(stream);
      src.connect(proc); proc.connect(ctx.destination);
      rec = {stream, ctx, proc, src, chunks, rate: ctx.sampleRate, t: Date.now(), btn: b};
      b.textContent = '⏹ 正在听…（点一下停）';
      note.textContent = '';
      rec.timer = setInterval(() => {
        const s = (Date.now() - rec.t) / 1000;
        if (s >= MAX_S) { stop(); } else { note.textContent = s.toFixed(0) + ' 秒'; }
      }, 200);
    } catch (e) { note.textContent = '⛔ 开不了麦克风：' + e.message; }
  }
  function stop() {
    const r = rec; rec = null;
    clearInterval(r.timer);
    r.btn.textContent = r.btn.dataset.rest;
    r.proc.disconnect(); r.src.disconnect();
    r.stream.getTracks().forEach(t => t.stop());
    r.ctx.close();
    let n = 0; r.chunks.forEach(c => n += c.length);
    if (n < r.rate * 0.3) { note.textContent = '太短了，再多说一点'; return; }
    const flat = new Float32Array(n);
    let k = 0;
    for (const c of r.chunks) { flat.set(c, k); k += c.length; }
    const pcm = toI16(flat);
    note.textContent = '在想…';
    if (r.btn.dataset.route === 'talk') { sendTalk(pcm, r.rate); } else { sendListen(pcm, r.rate); }
  }
  function b64(bytes) {
    let bin = '';
    for (let j = 0; j < bytes.length; j += 0x8000) {
      bin += String.fromCharCode.apply(null, bytes.subarray(j, j + 0x8000));
    }
    return encodeURIComponent(btoa(bin));
  }
  function sendListen(pcm, rate) {
    fetch('/listen', {
      method: 'POST',
      headers: {'Content-Type': 'application/x-www-form-urlencoded'},
      body: 'rate=' + rate + '&pcm=' + b64(new Uint8Array(pcm.buffer))
    }).then(res => res.json()).then(j => {
      if (j.error) { note.textContent = '⛔ ' + j.error; return; }
      location.href = '/';
    }).catch(e => { note.textContent = '⛔ ' + e; });
  }
  function sendTalk(pcm, rate) {
    // ⚠️ 那条连接只认 16 kHz ⇒ 先重采（⛔ 不是把 48 kHz 硬灌进去）
    const p16 = rate === 16000 ? pcm : resample(pcm, rate, 16000);
    note.textContent = '在想…（这条走 realtime 会话）';
    fetch('/talk', {
      method: 'POST',
      headers: {'Content-Type': 'application/x-www-form-urlencoded'},
      body: 'rate=16000&pcm=' + b64(new Uint8Array(p16.buffer))
    }).then(res => res.json()).then(j => {
      if (j.error) { note.textContent = '⛔ ' + j.error; return; }
      // ⭐ 它听到的 / 它要说的 —— 就地摆出来。
      //    ⛔ 它**不进主页那条历史**：这条不经过大脑，也就没有工具/记忆/人格（如实的标注）
      note.textContent = '👂 ' + j.heard + ' · 🤖 ' + j.reply +
        '（⭐ 这条走 realtime：⛔ 不经过大脑 —— 没有工具/记忆/人格）';
      const raw = atob(j.audio_wav_b64);
      const u8 = new Uint8Array(raw.length);
      for (let k = 0; k < raw.length; k++) { u8[k] = raw.charCodeAt(k); }
      // ⚠️ 用 **blob** 而不是 data: URL —— 这段音频几百 KB，data URL 又长又容易踩长度限制
      const url = URL.createObjectURL(new Blob([u8], {type: 'audio/wav'}));
      const old = document.getElementById('rtplay');
      if (old) { URL.revokeObjectURL(old.src); old.remove(); }
      const a = document.createElement('audio');
      a.id = 'rtplay'; a.controls = true; a.autoplay = true; a.src = url;
      note.parentNode.appendChild(a);
    }).catch(e => { note.textContent = '⛔ ' + e; });
  }
  // ⭐ 线性重采（⚠️ 同 `device/examples/realtime.rs` 那份：线性插值，⛔ 不是丢样本 —— 那会混叠）
  function resample(pcm, from, to) {
    const ratio = from / to, n = Math.floor(pcm.length / ratio), out = new Int16Array(n);
    for (let i = 0; i < n; i++) {
      const p = i * ratio, a = Math.floor(p), f = p - a;
      const s0 = pcm[a] === undefined ? 0 : pcm[a];
      const s1 = pcm[a + 1] === undefined ? s0 : pcm[a + 1];
      out[i] = Math.round(s0 + (s1 - s0) * f);
    }
    return out;
  }

  // ────────── ② 🔴 **连着聊**（持续双向：边灌边收 · 插话能打断）──────────
  //
  // ⭐ 它和上面那一排"按一下说一句"的区别就一条：**会话不关**。
  //    麦克风的音频**一直**往里灌、事件**一直**往外收 ⇒ ⭐ 断句交给服务端的 VAD，
  //    你插话时它自己会停（⛔ 你什么按钮都不用按）。
  //
  // ⚠️ 两个节奏（⭐ 这是这一块唯一需要动脑的地方）：
  //    · **喂**每 ~85 ms 一块（`createScriptProcessor` 每块 4096 帧）—— ⚠️ 一次只发一块，
  //      没回来就**丢掉**这一块（⛔ 不排队：排队会让声音越来越旧）
  //    · **收**每 ~120 ms 一次，而且 `wait_ms=0`（⭐ 只收已经来的 —— 服务端那边还要喂呢，⛔ 别叫它等）
  let rt = null;  // {id, stream, ctx, proc, src, rate, busy, polling, srcs, next, lastHeard, poll}
  if (rtbtn) { rtbtn.onclick = () => { rt ? rtStop() : rtStart(); }; }

  async function rtStart() {
    setRt('开一条会话…');
    try {
      const r0 = await fetch('/talk/open', {method: 'POST'});
      const j0 = await r0.json();
      if (j0.error) { setRt('⛔ ' + j0.error); return; }
      const stream = await navigator.mediaDevices.getUserMedia({audio: true});
      const ctx = new AudioContext();
      const proc = ctx.createScriptProcessor(4096, 1, 1);
      const src = ctx.createMediaStreamSource(stream);
      rt = {id: j0.id, stream: stream, ctx: ctx, proc: proc, src: src, rate: ctx.sampleRate,
            busy: false, polling: false, srcs: [], next: 0, lastHeard: '', poll: null};
      proc.onaudioprocess = e => rtFeed(new Float32Array(e.inputBuffer.getChannelData(0)));
      src.connect(proc); proc.connect(ctx.destination);
      rtbtn.textContent = '⏹ 连着聊中…（再点一下停）';
      setRt('⭐ 直接说话就行：它边听边答；⭐ 它说着的时候你插话，它会被打断');
      log('⭐ 会话开着（号 ' + j0.id + '）—— ⚠️ 这条不经过大脑：没有工具/记忆/人格');
      rt.poll = setInterval(rtPoll, 120);
    } catch (e) { setRt('⛔ 起不来：' + e.message); rt = null; }
  }

  function rtFeed(block) {
    if (!rt || rt.busy) { return; }   // ⚠️ 上一块还没回来 ⇒ **丢掉这一块**（⛔ 不排队）
    const pcm16 = resample(toI16(block), rt.rate, 16000);
    rt.busy = true;
    fetch('/talk/feed', {
      method: 'POST',
      headers: {'Content-Type': 'application/x-www-form-urlencoded'},
      body: 'id=' + rt.id + '&pcm=' + b64(new Uint8Array(pcm16.buffer))
    }).then(r => r.json()).then(j => { if (j.error) { setRt('⛔ ' + j.error); } })
      .catch(e => { setRt('⛔ 灌不进去：' + e); })
      .finally(() => { if (rt) { rt.busy = false; } });
  }

  async function rtPoll() {
    if (!rt || rt.polling) { return; }   // ⚠️ 上一次还没回来就别再发（⛔ 别堆一串请求）
    rt.polling = true;
    try {
      const r = await fetch('/talk/events', {
        method: 'POST',
        headers: {'Content-Type': 'application/x-www-form-urlencoded'},
        body: 'id=' + rt.id + '&wait_ms=0'
      });
      const j = await r.json();
      if (j.error) { setRt('⛔ ' + j.error); return; }
      (j.events || []).forEach(rtEvent);
    } catch (e) { setRt('⛔ 收不到：' + e); }
    finally { if (rt) { rt.polling = false; } }
  }

  function rtEvent(e) {
    if (e.kind === 'heard') {
      // ⭐⭐ **它在说的时候你开口了** ⇒ 服务端会把它打断（`interrupt_response`）。
      //     我们这边要干的事：**把上一段声音掐掉** —— ⛔ 别让两段声音叠着说。
      if (rtIsPlaying()) { rtStopPlay(); log('⛔（你那句把它打断了）'); }
      rt.lastHeard = e.text;
      setRt('👂 ' + e.text);            // ⭐ 你说的话**边听边显**（部分识别，一个字一个字涨）
    } else if (e.kind === 'spoken') {
      log('👂 ' + rt.lastHeard);          // ⭐ 到这儿才落进日志（partial 会刷屏）
      log('🤖 ' + e.text);
      setRt('⭐ 它在说…（你插话就能打断它）');
    } else if (e.kind === 'audio') {
      rtPlay(e.pcm_b64);                 // ⭐ 它那段声音**边到边放**
    } else if (e.kind === 'done') {
      setRt('⭐ 这一轮完了 —— 接着说就行');
      log('──');
    }
  }

  function rtIsPlaying() { return rt && rt.srcs.length > 0; }
  function rtStopPlay() {
    rt.srcs.forEach(s => { try { s.stop(); } catch (e) {} });
    rt.srcs = []; rt.next = 0;
  }
  function rtPlay(str) {
    // ⚠️ 小端 · **有符号**（⛔ 别把负数读成正的 —— 那样出来的是噪声）
    const raw = atob(str), n = raw.length >> 1, pcm = new Int16Array(n);
    for (let i = 0; i < n; i++) { pcm[i] = (raw.charCodeAt(2 * i) | (raw.charCodeAt(2 * i + 1) << 8)) << 16 >> 16; }
    // ⭐ **排着队放**（⛔ 不是"来一块放一块" —— 那样块跟块之间会一顿一顿）
    const buf = rt.ctx.createBuffer(1, n, 24000);
    const ch = buf.getChannelData(0);
    for (let i = 0; i < n; i++) { ch[i] = pcm[i] / 32768; }
    const s = rt.ctx.createBufferSource();
    s.buffer = buf; s.connect(rt.ctx.destination);
    const at = Math.max(rt.ctx.currentTime + 0.08, rt.next);
    s.start(at);
    rt.next = at + buf.duration;
    rt.srcs.push(s);
    s.onended = () => { if (rt) { rt.srcs = rt.srcs.filter(x => x !== s); } };
  }

  async function rtStop() {
    const r = rt; rt = null;            // ⚠️ 先摘状态：后面那些回调就不会再碰它
    clearInterval(r.poll);
    r.srcs.forEach(s => { try { s.stop(); } catch (e) {} });
    r.proc.disconnect(); r.src.disconnect();
    r.stream.getTracks().forEach(t => t.stop());
    r.ctx.close();
    // ⭐ 服务端那条也要关（⛔ 别留半死的连接 —— 它背后是个 openssl 子进程）。
    //    ⚠️ 就算这儿没关成，服务端也会在**闲置 120 s** 之后自己把它收掉（换个页面/关掉标签页都算）。
    await fetch('/talk/close', {
      method: 'POST',
      headers: {'Content-Type': 'application/x-www-form-urlencoded'},
      body: 'id=' + r.id
    }).catch(() => {});
    rtbtn.textContent = '🔴 连着聊（realtime）';
    setRt('⭐ 会话关了');
  }
})();
</script>
"#;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::http::parse_request;
    use std::sync::Arc;

    use brain_core::port::Value;
    use brain_device::xiaoxiaobai;
    use brain_device::{FakeBody, FakeLlm};

    fn app() -> App<FakeLlm, FakeBody> {
        App::without_notebook(brain_device::xiaoxiaobai_persona(), FakeLlm::say("你好呀，我是小小白。"), FakeBody::new(), xiaoxiaobai())
    }

    fn get(path: &str) -> Request {
        parse_request(&format!("GET {path} HTTP/1.1\r\n\r\n")).unwrap()
    }

    /// ⚠️ 只为"页面上该不该出现按钮"这条判据造的一只**假耳朵**（⛔ 它不真的听什么）。
    struct EarThatHears;
    impl brain_core::port::Ear for EarThatHears {
        fn hear(&self, _wav: &[u8]) -> Result<brain_core::port::Heard, String> {
            Ok(brain_core::port::Heard { text: "听见了".to_string(), language: None, emotion: None })
        }
    }

    /// ⭐ 配了**那条会话**的 App（⛔ 不联网）—— 用来验"页面上给不给那个按钮"。
    fn app_with_session() -> App<FakeLlm, FakeBody> {
        app().with_session(Arc::new(|| {
            Ok(Box::new(brain_device::fake::FakeSession::one_turn("听见了", "我很好", 240))
                as Box<dyn brain_core::port::Session + Send>)
        }))
    }

    fn post_form(path: &str, body: &str) -> Request {
        parse_request(&format!("POST {path} HTTP/1.1\r\n\r\n{body}")).unwrap()
    }

    /// ⭐ 走**完整那一条**（先问 `handles`，再 `handle`）—— 和 `App::handle` 里一样。
    fn web<L: Llm, B: Body, N: Notebook>(a: &App<L, B, N>, req: &Request) -> Response {
        if !handles(req) {
            return Response::not_found();
        }
        handle(a, req)
    }

    #[test]
    fn 首页能打开() {
        let res = web(&app(), &get("/"));
        assert_eq!(res.status, 200);
        assert!(res.body_str().contains("小小白"));
    }

    #[test]
    fn 说一句会出现在页面上() {
        let a = app();
        let res = web(&a, &post_form("/chat", "message=%E4%BD%A0%E5%A5%BD")); // "你好"
        assert_eq!(res.status, 200);
        assert!(res.body_str().contains("你好"), "用户那句没上页面");
        assert!(res.body_str().contains("你好呀，我是小小白。"), "回复没上页面");
    }

    #[test]
    fn 空提交不打模型() {
        let a = app();
        let res = web(&a, &post_form("/chat", "message=+"));
        assert_eq!(res.status, 200);
        assert!(!res.body_str().contains("小小白<span"), "空提交不该产生一轮对话");
    }

    #[test]
    fn 提示词不许混进对话页() {
        // ⭐ 只验这一半 —— 另一半（"去 `/prompt` 看得到"）现在归 `app` 管了
        //    （`/prompt` 是**自省**，⛔ 不是网页 —— 所以它不在这一层）。
        let a = app();
        let res = web(&a, &post_form("/chat", "message=hi"));
        assert!(!res.body_str().contains("[身体控制]"), "⛔ system 提示词混进对话页了");
        assert!(!res.body_str().contains("robot_walk"), "⛔ 工具表也混进来了");
    }

    #[test]
    fn 网页不管_prompt_那条() {
        // ⚠️ 抢了的症状很贼：**关掉 `web` feature 那条路整个消失**，而你以为它还在
        let r = get("/prompt");
        assert!(!handles(&r), "⛔ 网页把 `/prompt` 抢走了 —— 它是自省，不该跟着界面走");
    }

    #[test]
    fn 用户输入被转义_不会变成页面上的脚本() {
        let a = app();
        let evil = "%3Cscript%3Ealert(1)%3C%2Fscript%3E";
        let res = web(&a, &post_form("/chat", &format!("message={evil}")));
        assert!(!res.body_str().contains("<script>alert"), "⛔ 注入进去了");
        assert!(res.body_str().contains("&lt;script&gt;"), "应该被转义");
    }

    #[test]
    fn 喂一份资料_进得去_而且页面上条数会涨() {
        let path = std::env::temp_dir().join(format!("agp-web-learn-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let nb = brain_device::FileNotebook::open(&path).unwrap();
        let a = App::new(brain_device::xiaoxiaobai_persona(), FakeLlm::say("好"), FakeBody::new(), nb, xiaoxiaobai());

        let res = web(&a, &post_form("/learn", "title=%E4%BF%9D%E5%85%BB&text=%E6%AF%8F%E4%B8%89%E4%B8%AA%E6%9C%88%E4%B8%8A%E6%B2%B9"));
        assert_eq!(res.status, 200);
        assert!(res.body_str().contains("喂进去了"), "{}", res.body_str());

        let page = web(&a, &get("/")).body_str().to_string();
        assert!(page.contains("知识库 1 篇"), "条数没涨：{page}");
        assert!(page.contains("教它一份资料"), "页面上没有那个口子");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 喂空的要说清_不许假装收下了() {
        let path = std::env::temp_dir().join(format!("agp-web-empty-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        let nb = brain_device::FileNotebook::open(&path).unwrap();
        let a = App::new(brain_device::xiaoxiaobai_persona(), FakeLlm::say("好"), FakeBody::new(), nb, xiaoxiaobai());

        let res = web(&a, &post_form("/learn", "title=x&text=++"));
        assert!(res.body_str().contains("资料内容是空的"), "{}", res.body_str());
        assert!(!res.body_str().contains("喂进去了"), "⛔ 空的竟然说喂进去了");

        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn 有嗓子时页面才有播放器_没嗓子时不给() {
        // ⛔ 不给一个**点了报错**的按钮 —— 那比没有更坏
        let plain = app();
        web(&plain, &post_form("/chat", "message=hi"));
        let page = web(&plain, &get("/")).body_str().to_string();
        assert!(!page.contains("<audio"), "没嗓子却给了播放器");
        // ⚠️ `preload="none"` —— 合成**要花钱**，不该一打开页面就全念一遍
        assert!(!page.contains("preload=\"none\""), "没嗓子时不该有 audio 标签");
    }

    #[test]
    fn 换一个身体_网页上的名字也跟着换() {
        // 🧪 2026-12-08 用户实测发现的：`make chat SCENARIO=microduck` 它自称"小鸭子"，
        //    而**网页那一半还挂着写死的「小小白」**（title / h1 / 发言人标签 三处）。
        //    ⭐ 名字是场景给的（`App::name()`）⇒ 三处都得跟着换，⛔ 一个都不许写死。
        let a = App::without_notebook(
            brain_device::microduck_persona(),
            FakeLlm::say("你好呀，我是小鸭子。"),
            FakeBody::new(),
            brain_device::microduck(),
        );
        let res = web(&a, &post_form("/chat", "message=%E4%BD%A0%E5%A5%BD"));
        let page = res.body_str();
        assert!(page.contains("小鸭子"), "网页上没跟着改名：{page}");
        assert!(!page.contains("小小白"), "⛔ 网页上还有旧名字");
    }

    // ── ⭐⭐ 8.4 的判据（网页这一半）：**🎤 那条可以切到走会话**（而且两条并存）──

    #[test]
    fn 两条都配了_就给三个控件() {
        let a = app_with_session().with_ear(Arc::new(EarThatHears));
        let page = web(&a, &get("/")).body_str().to_string();
        assert!(page.contains("data-route=\"listen\""), "⛔ 有耳朵却没给旧那条的按钮：{page}");
        assert!(page.contains("data-route=\"talk\""), "⛔ 有会话却没给那条的按钮：{page}");
        assert!(page.contains("id=\"rtbtn\""), "⛔ 有会话却没给「连着聊」那一块（⭐ 那才是持续双向）");
        // ⭐ **如实标注**：那条**不经过大脑**（这是它和旧那条最大的差别，⛔ 别让人以为它俩一样）
        assert!(page.contains("不经过大脑"), "⛔ 页面上没说清那条不走大脑");
        // ⚠️ **如实标注**：连着聊点开之后**麦克风是常开的**
        assert!(page.contains("一直开着麦克风"), "⛔ 页面上没说清麦克风会一直开着");
    }

    #[test]
    fn 只有会话时_不给走大脑那个按钮() {
        let page = web(&app_with_session(), &get("/")).body_str().to_string();
        assert!(page.contains("data-route=\"talk\""), "⛔ 有会话却没给按钮");
        assert!(page.contains("id=\"rtbtn\""), "⛔ 有会话却没给「连着聊」那一块");
        assert!(!page.contains("data-route=\"listen\""), "⛔ 没耳朵却给了旧那条的按钮");
        // ⭐ 有按钮 ⇒ 那块提示的壳子（`micnote`）也得在（⭐ 那些按钮的提示都往它里面写）
        assert!(page.contains("id=\"micnote\""), "⛔ 有按钮却没有写提示的地方");
        // ⚠️ 反过来：**一个按钮都没有**的时候，连那块壳子都不该给（那个测在下面那条里）
    }

    #[test]
    fn 两条都没配_一个控件都不给() {
        // ⛔ 别给一个点了报错的按钮（同播放器那条）
        let page = web(&app(), &get("/")).body_str().to_string();
        assert!(!page.contains("data-route="), "⛔ 两条都没配却给了 🎤：{page}");
        assert!(!page.contains("id=\"rtbtn\""), "⛔ 没配会话却给了「连着聊」：{page}");
        assert!(!page.contains("<script>"), "⛔ 一个控件都没有，那段 JS 也不该在：{page}");
    }

    #[test]
    fn 上一轮下发了什么要摆出来() {
        let a = App::without_notebook(
            brain_device::xiaoxiaobai_persona(),
            FakeLlm::calls("robot_walk", vec![("seconds", Value::Num(2.0))]),
            FakeBody::new(),
            xiaoxiaobai(),
        );
        let res = web(&a, &post_form("/chat", "message=%E8%B5%B0"));
        assert!(res.body_str().contains("下发给小脑"), "意图没摆出来：{}", res.body_str());
    }

    #[test]
    fn 被拒的也要摆出来() {
        let a = App::without_notebook(
            brain_device::xiaoxiaobai_persona(),
            FakeLlm::calls("robot_fly", vec![]),
            FakeBody::new(),
            xiaoxiaobai(),
        );
        let res = web(&a, &post_form("/chat", "message=%E9%A3%9E"));
        assert!(res.body_str().contains("被拒"), "被拒没摆出来：{}", res.body_str());
    }

    #[test]
    fn 网页那几条路由都在认领名单里() {
        // ⚠️ 漏一条的症状是"页面 404" —— 而 `handles` 和 `handle` 是**两张表**，
        //    不一致就会出这种 bug（所以这条判据把两张表钉在一起）
        for (m, p) in [("GET", "/"), ("POST", "/chat"), ("POST", "/learn")] {
            let r = parse_request(&format!("{m} {p} HTTP/1.1\r\n\r\n")).unwrap();
            assert!(handles(&r), "`handles` 没认领 {m} {p}，但 `handle` 认识它");
        }
    }

    #[test]
    fn 不属于网页的路由不许认领() {
        // ⭐ 这几条是 `App` 的（JSON 面 / 自省）—— 网页**不许抢**。
        //    ⚠️ 抢了的症状很贼：**关掉 `web` feature 那条路就整个消失**，
        //       而你以为它还在（因为它一直能用）。
        for (m, p) in [
            ("POST", "/api/chat"),
            ("POST", "/listen"),
            ("GET", "/say"),
            ("GET", "/health"),
            ("GET", "/prompt"), // ⭐ 自省，⛔ 不是网页
        ] {
            let r = parse_request(&format!("{m} {p} HTTP/1.1\r\n\r\n")).unwrap();
            assert!(!handles(&r), "⛔ 网页把 `App` 的路由 {m} {p} 抢走了");
        }
    }

    #[test]
    fn 认领的和能处理的必须是一回事() {
        // ⭐ 把 `handles`（认领）和 `handle`（真出响应）钉在一起 ——
        //    两张表不一致 = "认领了却出 404"，而那看起来像"页面坏了"
        let a = app();
        for (m, p) in [("GET", "/"), ("POST", "/chat"), ("POST", "/learn")] {
            let r = parse_request(&format!("{m} {p} HTTP/1.1\r\n\r\n")).unwrap();
            assert!(handles(&r));
            // ⛔ 不该是 404（认领了就该有东西）
            assert_ne!(handle(&a, &r).status, 404, "{m} {p} 认领了却出 404");
        }
    }
}
