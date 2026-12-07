//! # agentd —— 大脑服务：把 `core` + `device` 组装成一个**能用**的东西
//!
//! > **逻辑在 `core` · 实现在 `device` · 这里只组装和起壳。**
//! > ⛔ 这个文件里不该有业务逻辑（有的话就是放错层了）。
//!
//! ```text
//! agentd demo                                    脱机演示（假大脑按脚本，⛔ 不联网不花钱）
//! agentd serve [--live] [--host H] [--port N]    网页对话（默认 127.0.0.1:8090）
//! agentd chat  [--live]                          终端对话
//! ```
//!
//! ⚠️ **`--live` 才用真模型**。不给就是假大脑：
//! - `serve` 用 [`FakeLlm::echo`]（**回声**）—— 用来验管道，⛔ 不是智能
//! - `chat` 同理
//!
//! ⭐ 这样 `agentd` **今天就能跑**（还没拿到额度也能把网页/终端这条路验通），
//!    等额度到了，加一个 `--live` 就是真的。

mod app;
mod demo;
mod eval;
mod http;
mod server;
// ⭐ 网页 UI —— ⛔ **关掉它（`--no-default-features`）剩下的就是"没有界面的 HTTP 大脑"**，
//    而那正是"agentd 能不能被 SuperDuck 拿走"的判据。见 `Cargo.toml` 的 `[features]`。
#[cfg(feature = "web")]
mod web;

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::sync::Arc;

use brain_core::port::{Body, Llm, Notebook};
use brain_core::prompt::Persona;
use brain_device::{CurlTransport, FakeBody, FakeLlm, FileNotebook, LlmHttp, TtsHttp};

use crate::app::App;

/// 评测用的临时笔记本路径（⭐ **每跑一次一个**，跑完不管）。
fn eval_notes_path() -> PathBuf {
    std::env::temp_dir().join(format!("xiaoxiaobai-eval-{}.json", std::process::id()))
}

/// 笔记本存哪儿。
///
/// ⚠️ 默认放在**用户数据目录**（⛔ **不是仓库里**）——
///    它是**要长期留着的用户数据**，不该跟着 git 走。
///    也可以 `NOTES_PATH=…` 盖掉（换机器、上板都要用得上）。
fn notes_path() -> PathBuf {
    if let Ok(p) = std::env::var("NOTES_PATH") {
        if !p.trim().is_empty() {
            return PathBuf::from(p.trim());
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    PathBuf::from(home).join(".local/share/xiaoxiaobai/notes.json")
}

/// 服务要干什么。
enum Mode {
    Serve { host: String, port: u16 },
    Chat,
    /// ⭐ 跑一遍用例集，出成绩单（见 `eval.rs`）。
    Eval { repeat: usize, quiet: bool },
}

fn main() {
    std::process::exit(run());
}

fn run() -> i32 {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // ── 解析参数（⛔ 不引 clap —— 就这么几个）──
    let mut cmd: Option<String> = None;
    let mut live = false;
    let mut no_notes = false;
    let mut host = "127.0.0.1".to_string();
    let mut port: u16 = 8090;
    let mut repeat: usize = 1;
    let mut quiet = false;

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--live" => live = true,
            // ⚠️ 排障用：怀疑记忆那块在捣乱时把它摘掉
            "--no-notes" => no_notes = true,
            "--quiet" => quiet = true,
            "--repeat" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<usize>().ok()) {
                    Some(v) => repeat = v,
                    None => return usage("--repeat 后面要给个正整数"),
                }
            }
            "--host" => {
                i += 1;
                match args.get(i) {
                    Some(v) => host = v.clone(),
                    None => return usage("--host 后面要给个地址"),
                }
            }
            "--port" => {
                i += 1;
                match args.get(i).and_then(|v| v.parse::<u16>().ok()) {
                    Some(v) => port = v,
                    None => return usage("--port 后面要给个 1–65535 的数"),
                }
            }
            "-h" | "--help" | "help" => return help(),
            other if other.starts_with('-') => return usage(&format!("不认识的选项 {other}")),
            other => {
                if cmd.is_some() {
                    return usage("只给一个命令");
                }
                cmd = Some(other.to_string());
            }
        }
        i += 1;
    }

    let mode = match cmd.as_deref() {
        Some("demo") => {
            demo::run();
            return 0;
        }
        Some("serve") => Mode::Serve { host, port },
        Some("chat") => Mode::Chat,
        Some("eval") => Mode::Eval { repeat, quiet },
        Some(other) => return usage(&format!("不认识的命令 {other}")),
        None => return help(),
    };

    // ── 组装：真模型 还是 假大脑 ──
    let persona = Persona::default();
    let body = FakeBody::new();
    // ⭐⭐ **这个身体的目录** —— ⚠️ **换落地应用就换这一行**（⛔ core 一个字不动）。
    //    这里是「小小白」那份（双足 + 双臂 + 滑板鞋）—— ⚠️ 它是**一个样例**，不是平台规定。
    let catalog = brain_device::fake::xiaoxiaobai();

    // ⭐ 笔记本（长期记忆 + 知识库）—— `chat` / `serve` 都接上，⛔ 只有 demo 不接。
    // ⚠️ `--no-notes` 是**排障用的**（怀疑记忆这块在捣乱时把它摘掉）。
    //    ⛔ 它**不是**"读不到就悄悄退化" —— 那会把用户的记忆丢掉而没人发现。
    if no_notes {
        println!("⚠️ --no-notes：这次不接笔记本，记东西会明确回「没配」\n");
        return if live {
            match LlmHttp::from_env(CurlTransport::default()) {
                Ok(llm) => run_app(Arc::new(App::without_notebook(persona, llm, body, catalog)), mode),
                Err(why) => {
                    eprintln!("⛔ 起不了真模型：{why}");
                    2
                }
            }
        } else {
            run_app(Arc::new(App::without_notebook(persona, FakeLlm::echo(), body, catalog)), mode)
        };
    }

    // ⭐⭐ **评测用【临时】笔记本** ——
    //     ⛔ 不然「记名字」那条用例每跑一次就往**用户的真笔记本**里塞一条。
    let path = if matches!(mode, Mode::Eval { .. }) { eval_notes_path() } else { notes_path() };
    let notebook = match FileNotebook::open(&path) {
        Ok(n) => n,
        Err(why) => {
            eprintln!("⛔ 打不开笔记本：{why}");
            return 2;
        }
    };
    let (m, d) = notebook.stats();
    println!("笔记本 {}（记忆 {m} 条 · 知识库 {d} 篇）", path.display());

    if live {
        match LlmHttp::from_env(CurlTransport::default()) {
            Ok(llm) => {
                println!("⭐ 用真模型：{} @ {}", llm.config().model, llm.config().base_url);
                let app = App::new(persona, llm, body, notebook, catalog);
                // ⭐ **嗓子** —— 和模型是**同一把 key**（TTS 也是那个账号的能力）。
                // ⚠️ 它起不来**不该让整个服务起不来**（大脑照样能聊），
                //    但 ⛔ 也不许悄悄算了 —— 明确说一声，页面上就没有播放器。
                let app = match TtsHttp::from_env(CurlTransport::default()) {
                    Ok(t) => {
                        println!("⭐ 嗓子：{}（音色 {}）—— 网页上每条回复都能「念出来」", t.model(), t.voice());
                        app.with_voice(Arc::new(t))
                    }
                    Err(why) => {
                        eprintln!("⚠️ 起不了嗓子：{why}");
                        eprintln!("   （浏览器里就没有「念出来」了；大脑本身不受影响）");
                        app
                    }
                };
                // ⭐ **耳朵** —— 同一条命：起不来不该拖着整个服务一起倒
                let app = match brain_device::AsrHttp::from_env(CurlTransport::default()) {
                    Ok(a) => {
                        println!("⭐ 耳朵：{} —— 网页上能按🎤说话（浏览器录裸 PCM、服务端套 WAV 头）", a.model());
                        app.with_ear(Arc::new(a))
                    }
                    Err(why) => {
                        eprintln!("⚠️ 起不了耳朵：{why}");
                        eprintln!("   （浏览器里就没有🎤了）");
                        app
                    }
                };
                println!();
                run_app(Arc::new(app), mode)
            }
            Err(why) => {
                eprintln!("⛔ 起不了真模型：{why}");
                eprintln!("   （⛔ 密钥只从环境变量读；加 --live 之前先 export 好）");
                2
            }
        }
    } else {
        println!("（假大脑模式 —— 加 --live 才用真模型和嗓子）\n");
        run_app(Arc::new(App::new(persona, FakeLlm::echo(), body, notebook, catalog)), mode)
    }
}

/// ⭐ 两种前端共用一个 `App` —— 于是"网页能聊"和"终端能聊"是**同一份大脑**。
fn run_app<L, B, N>(app: Arc<App<L, B, N>>, mode: Mode) -> i32
where
    L: Llm + Send + Sync + 'static,
    B: Body + Send + Sync + 'static,
    N: Notebook + Send + Sync + 'static,
{
    match mode {
        Mode::Serve { host, port } => match server::serve(app, &host, port) {
            Ok(()) => 0,
            Err(why) => {
                eprintln!("⛔ {why}");
                2
            }
        },
        Mode::Chat => cli_chat(&app),
        Mode::Eval { repeat, quiet } => eval::run(&app, repeat, quiet),
    }
}

/// 终端对话。⚠️ 和网页**共用同一个 `App`** —— 所以历史/提示词是一套。
fn cli_chat<L, B, N>(app: &App<L, B, N>) -> i32
where
    L: Llm + Send + Sync + 'static,
    B: Body + Send + Sync + 'static,
    N: Notebook + Send + Sync + 'static,
{
    println!("终端对话（打 exit 或 Ctrl-D 结束）");

    let stdin = std::io::stdin();
    loop {
        print!("\n你：");
        let _ = std::io::stdout().flush();

        let mut line = String::new();
        match stdin.lock().read_line(&mut line) {
            Ok(0) => break, // Ctrl-D
            Ok(_) => {}
            Err(why) => {
                eprintln!("⛔ 读不了输入：{why}");
                return 2;
            }
        }
        let said = line.trim();
        if said.is_empty() {
            continue;
        }
        if matches!(said, "exit" | "quit" | "/bye") {
            break;
        }

        match app.say(said) {
            Ok(report) => {
                if !report.reply.trim().is_empty() {
                    println!("小小白：{}", report.reply.trim());
                }
                for i in &report.intents {
                    println!("  ⭐ 下发给小脑：{}", app::intent_text(i));
                }
                for x in &report.refused {
                    println!("  ⛔ 被拒：{x}");
                }
            }
            // ⚠️ 出错要把它说的话带上（可能带服务端原话），⛔ 不吞掉
            Err(why) => println!("⛔ {why}"),
        }
    }
    println!("\n再见。");
    0
}

fn usage(bad: &str) -> i32 {
    eprintln!("⛔ {bad}\n");
    help()
}

fn help() -> i32 {
    println!(
        "agentd —— 小小白的大脑\n\
         \n\
         用法：\n\
         \x20 agentd demo                                    脱机演示（假大脑按脚本）\n\
         \x20 agentd serve [--live] [--host H] [--port N]    网页对话（默认 127.0.0.1:8090）\n\
         \x20 agentd chat  [--live]                          终端对话\n\
         \x20 agentd eval  [--live] [--repeat N] [--quiet]     ⭐ 跑用例集出成绩单\n\
         \n\
         ⚠️ 不给 --live 就是假大脑（回声），只用来验管道，⛔ 不是智能。\n\
         ⭐ --live 的密钥只从环境变量读（默认 DASHSCOPE_API_KEY）；\n\
         \x20   端点/模型也能盖：LLM_BASE_URL / LLM_MODEL\n\
         ⭐ 笔记本（记忆 + 知识库）默认在 ~/.local/share/xiaoxiaobai/notes.json；\n\
         \x20   NOTES_PATH=… 可以换地方；--no-notes 摘掉它（排障用）\n\
         ⛔ 服务没有 HTTPS、没有登录 —— 默认只听 127.0.0.1，别往公网放。"
    );
    0
}
