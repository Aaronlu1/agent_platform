//! ⭐ 一次**真**对话 —— 拿真 key 验"通不通"。
//!
//! 跑法：`make live`（或 `cargo run -p brain-device --example live_chat`）
//!
//! ⛔ **密钥只从环境变量读**（`Config::from_env`）—— 不进代码、不进仓库、不进 argv。
//! ⚠️ 它**会花钱 / 用额度**，所以**不在 `make check` 里**（那条路必须不联网）。
//!
//! 打两轮：
//! ① 纯聊天 —— 验"鉴权 + 流式 + 中文"这条最基本的
//! ② 带工具表让它走两步 —— 验"**工具调用**"这条（大脑的命门）
//!
//! ⚠️ 失败时**原样打印服务端的报错** —— ⛔ 不猜原因。
//!    （同上游那条日志准则：报错只许说知道的事实。）
//!    常见两种，形状不一样，别搞混：
//!
//! | 报错 | 意思是 |
//! |---|---|
//! | `HTTP 401` / `invalid api key` | **key 不对** |
//! | `403 AccessDenied.Unpurchased` | key 对，但**这个模型没额度**（没充值 / 没领免费额度 / 没实名认证）|

use brain_core::port::{Llm, Msg};
use brain_device::{CurlTransport, LlmHttp};

fn main() {
    let transport = CurlTransport::default();
    let mut llm = match LlmHttp::from_env(transport) {
        Ok(v) => v,
        Err(why) => {
            eprintln!("⛔ {why}");
            std::process::exit(2);
        }
    };

    println!("端点 {}", llm.config().base_url);
    println!("模型 {}", llm.config().model);
    println!("（密钥从 {} 读，⛔ 不打印）\n", llm.config().key_env);

    // ── ① 纯聊天 ──
    println!("── ① 纯聊天 ──");
    match llm.chat(&[Msg::system("你是小小白。"), Msg::user("用五个字打个招呼")], &[]) {
        Ok(out) => println!("✅ 通了：{}", out.text.trim()),
        Err(why) => {
            eprintln!("⛔ {why}");
            std::process::exit(1);
        }
    }
    println!();

    // ── ② 带工具表 —— 验大脑的命门 ──
    // ⚠️ 工具表**由场景给**（这里是「小小白」那份样例）—— ⛔ core 里没有默认的那张。
    let catalog = brain_device::fake::xiaoxiaobai();
    println!("── ② 带工具表（问它会不会调 robot_walk）──");
    match llm.chat(&[Msg::user("往前走两步")], &catalog.tools) {
        Ok(out) => {
            if out.text.trim().is_empty() {
                println!("（它没说话）");
            } else {
                println!("它说：{}", out.text.trim());
            }
            if out.calls.is_empty() {
                println!("⚠️ 它这一轮**没有调工具** —— 工具调用没验上（不代表坏，但没验到）");
            }
            for c in &out.calls {
                println!("⭐ 它要调 {}：{:?}", c.name, c.args);
            }
        }
        Err(why) => {
            eprintln!("⛔ {why}");
            std::process::exit(1);
        }
    }
}
