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
    // ⭐ **要哪个身体**（名字 = `device/src/scenario.rs` 里那两个样例函数）
    let mut scenario = "xiaoxiaobai".to_string();

    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--live" => live = true,
            // ⚠️ 排障用：怀疑记忆那块在捣乱时把它摘掉
            "--no-notes" => no_notes = true,
            "--quiet" => quiet = true,
            // ⭐ 换一个身体 —— ⚠️ 只换**场景那一份目录**，⛔ `core` 一个字不动
            "--scenario" => {
                i += 1;
                match args.get(i) {
                    Some(v) => scenario = v.clone(),
                    None => return usage("--scenario 后面要给个名字（xiaoxiaobai / microduck）"),
                }
            }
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

    // ⭐⭐ **换场景也能跑 eval 了**（2026-12-08）——
    //    ⚠️ 原来这儿是**硬拒**："小小白那套用例里写着 `robot_walk`，拿它去评别的身体只会误导"。
    //    ⭐ 现在改成：**用例自己标着"需要哪些工具"**（`Case::needs`）⇒ 场景里没有的就**跳过**，
    //       而且成绩单上**明说跳了哪几条**（⛔ 不许悄悄跳过 —— 那样分数是假的）。
    //    ⇒ 一句话：**一个场景 = 一份人格 + 一份目录**，用例集不再跟场景绑死。
    if matches!(mode, Mode::Eval { .. }) {
        println!("⭐ 用例集**按需挑**：每条用例自己标着需要哪些工具（见 `eval.rs` 的 `CASES`）");
        println!("   ⇒ 这个场景没有的工具对应的那几条，会**跳过并明说**（⛔ 不悄悄跳）。");
    }

    // ── 组装：真模型 还是 假大脑 ──
    let body = FakeBody::new();
    // ⭐⭐ **一个场景 = 一份人格 + 一份目录** —— ⚠️ **换落地应用就换这一行**（⛔ core 一个字不动）。
    //    🧪 2026-12-07 起有了**两份样例**：小小白（有手）· microduck（**没有手**）。
    //    ⭐ 两份摆在一起，就是为了让"换身体/换产品"这件事**看得见**（`--scenario` 挑）。
    //
    // ⚠️⚠️ **人格也在场景那份里** —— 🧪 起因是一个真跑出来的 bug：
    //    拿 microduck 的目录去聊，它**自称「小小白」**（因为人格原来写死在
    //    `core::prompt::Persona::default()` 里，那是【小小白这个产品】的脸）。
    //    ⇒ ⭐ 同一个道理：**"你是谁、什么性格"是【场景/产品】的**，⛔ 平台层不预置一份。
    let (persona, catalog) = match scenario.as_str() {
        "xiaoxiaobai" => (brain_device::xiaoxiaobai_persona(), brain_device::xiaoxiaobai()),
        "microduck" => (brain_device::microduck_persona(), brain_device::microduck()),
        other => {
            return usage(&format!(
                "没有这个场景 {other}（样例只有 xiaoxiaobai / microduck，见 device/src/scenario.rs）"
            ))
        }
    };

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
    // ⭐ 换过身体就说一声 —— 不然"它怎么忽然不会挥手了"会让人摸不着头脑
    if scenario != "xiaoxiaobai" {
        println!(
            "⭐ 场景：{scenario} —— ⚠️ 这个身体会什么在 `device/src/scenario.rs`（⛔ core 一个字没改）"
        );
    }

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

                // ⭐⭐ **那条 realtime 会话**（甲那条路）—— 同一条命：起不来就**只是这条没有**，
                //    ⛔ 不影响旧的 HTTP 拼装那条（⭐ 两条并存，想走哪条由调用方挑）。
                //
                // ⚠️ 存的是"**怎么开一条新的**"（会话有状态，⛔ 不能几条请求共用一条）。
                let app = match brain_device::SessionConfig::from_env() {
                    Ok(cfg) => {
                        println!("⭐ 会话（realtime）：{} —— `POST /talk` 走那条（⛔ 不经过 Brain）", cfg.path);
                        app.with_session(Arc::new(move || {
                            brain_device::WsSession::open(&cfg)
                                .map(|s| Box::new(s) as Box<dyn brain_core::port::Session + Send>)
                        }))
                    }
                    Err(why) => {
                        eprintln!("⚠️ 起不了那条会话：{why}");
                        eprintln!("   （`POST /talk` 会明确说没配；旧的 /listen 那条照常）");
                        app
                    }
                };
                if app.has_session() {
                    println!("   （⭐ 两条路并存：/talk 走 realtime · /listen 走 HTTP 拼装）");
                }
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
                    // ⭐ 名字**从场景那份人格来** —— ⛔ 不写死（换了身体它会改名）
                    println!("{}：{}", app.name(), report.reply.trim());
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
        "agentd —— 大脑服务（把 core + device 组装成一个能跑的东西）\n\
         \n\
         用法：\n\
         \x20 agentd demo                                    脱机演示（假大脑按脚本）\n\
         \x20 agentd serve [--live] [--host H] [--port N]    网页对话（默认 127.0.0.1:8090）\n\
         \x20 agentd chat  [--live]                          终端对话\n\
         \x20 agentd eval  [--live] [--repeat N] [--quiet]     ⭐ 跑用例集出成绩单\n\
         \n\
         ⭐ --scenario 换一个身体（样例：xiaoxiaobai / microduck）—— ⛔ core 一个字不改\n\
         \x20   例：agentd chat --live --scenario microduck（那个鸭子**没有手**）\n\
         ⚠️ eval ⛔ 不能配合别的场景 —— 用例集是【产品】的验收标准，换个身体要另写一份\n\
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
