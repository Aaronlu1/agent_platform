//! 把请求从 socket 上读下来 → 交给 [`crate::app::App`] → 把响应写回去。
//!
//! ⚠️ **这一层只做 IO** —— 逻辑一个字都不在这里（在 `core`），
//!    路由也不在这里（在 `app`）。所以它**自己不需要判据** ——
//!    这也是把 `parse_request` / `handle` 抽成纯函数的原因。
//!
//! ## ⛔ 两条安全默认
//!
//! 1. **默认只听 `127.0.0.1`** —— ⛔ 不是 `0.0.0.0`。
//!    这服务**没有 HTTPS、没有登录**，打开就是明文。
//!    要听局域网得显式给 `--host 0.0.0.0`，而且**你自己知道你在干什么**。
//! 2. **连接有超时** —— 卡住的客户端不许把线程一直占着。

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::Duration;

use brain_core::port::{Body, Llm, Notebook};

use crate::app::App;
use crate::http::{parse_request, render, Response};

/// 请求体上限 —— ⛔ 别让一个超大的 POST 把内存吃光。
///
/// ⚠️ 它要放得下**一段录音**：48 kHz 单声道 16 位 = 96 KB/s，
///    编成 base64 再 ×1.33 ⇒ 30 秒约 **3.8 MB**。
///    原来是 256 KB —— 那只够 **2.7 秒**，而且症状是"说了半句话它没反应"
///    （客户端会看到连接被断，而**看起来像网络问题**）。
///
/// ⚠️ 放到 16 MB 是因为这个服务**只听 127.0.0.1、单用户、没有登录** ——
///    ⛔ 要是哪天开给局域网了，这个数要跟着一起想。
const MAX_BODY: usize = 16 * 1024 * 1024;
const IO_TIMEOUT: Duration = Duration::from_secs(20);

pub fn serve<L, B, N>(app: Arc<App<L, B, N>>, host: &str, port: u16) -> Result<(), String>
where
    L: Llm + Send + Sync + 'static,
    B: Body + Send + Sync + 'static,
    N: Notebook + Send + Sync + 'static,
{
    let addr = format!("{host}:{port}");
    let listener = TcpListener::bind(&addr).map_err(|e| format!("起不了服务（{addr}）：{e}"))?;

    println!("小小白的大脑在 http://{addr}/");
    if host != "127.0.0.1" && host != "localhost" {
        println!("⚠️ 注意：你把它开在了 {host} —— 这服务没有 HTTPS、没有登录，是明文。");
    }
    println!("（⛔ 别往公网放。Ctrl-C 停。）");

    for stream in listener.incoming() {
        let Ok(stream) = stream else { continue };
        let app = Arc::clone(&app);
        // 一个连接一个线程 —— 自家用够了。⛔ 不引线程池。
        std::thread::spawn(move || {
            let _ = handle_conn(&app, stream);
        });
    }
    Ok(())
}

fn handle_conn<L, B, N>(app: &App<L, B, N>, mut stream: TcpStream) -> std::io::Result<()>
where
    L: Llm + Send + Sync + 'static,
    B: Body + Send + Sync + 'static,
    N: Notebook + Send + Sync + 'static,
{
    let _ = stream.set_read_timeout(Some(IO_TIMEOUT));
    let _ = stream.set_write_timeout(Some(IO_TIMEOUT));

    let mut reader = BufReader::new(stream.try_clone()?);

    // ── 头 ──
    let mut head = String::new();
    let mut content_len = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            break;
        }
        if line == "\r\n" || line == "\n" {
            break;
        }
        let lower = line.to_ascii_lowercase();
        if let Some(v) = lower.strip_prefix("content-length:") {
            content_len = v.trim().parse().unwrap_or(0);
        }
        head.push_str(&line);
    }

    // ── 体 ──
    let want = content_len.min(MAX_BODY);
    let mut body = vec![0u8; want];
    if want > 0 {
        reader.read_exact(&mut body)?;
    }

    // ⚠️ 拼报文这一步单独抽了个纯函数 —— 这里曾经多拼一个空行，
    //    症状是"表单 400、JSON 却是好的"（见 `http::assemble` 的注释）。
    let raw = crate::http::assemble(&head, &body);

    // ── 交给 app ──
    let (res, logged) = match parse_request(&raw) {
        Ok(req) => {
            let started = std::time::Instant::now();
            let r = app.handle(&req);
            // ⭐ 一行一条 —— 出问题时这行能定位到是哪个请求
            let logged = format!("{} {} → {}  {} ms", req.method, req.path, r.status, started.elapsed().as_millis());
            (r, logged)
        }
        // ⚠️ 看不懂就说看不懂，⛔ 不猜
        Err(why) => (Response::text(400, format!("看不懂这个请求：{why}\n")), format!("（畸形请求：{why}）")),
    };
    println!("{logged}");

    stream.write_all(&render(&res))?;
    stream.flush()
}
