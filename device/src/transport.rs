//! **传输层** —— 借 `curl` 说的那层 HTTP。
//!
//! # ⭐ 为什么它单独一个模块（⛔ 不住在 `llm_http` 里）
//!
//! 因为它**不是"对话"的一部分** —— 三个能力都用它：
//!
//! | 谁用 | 干什么 |
//! |---|---|
//! | [`crate::llm_http`] | 对话（OpenAI 兼容 · 流式） |
//! | [`crate::tts`] | 嗓子（文本 → wav） |
//! | [`crate::asr`] | 耳朵（wav → 文本） |
//!
//! ⚠️ 住在 `llm_http` 里的话，一个「**只要嗓子、不要对话**」的场景
//!    会被迫拖进整个对话客户端 ⇒ feature 就切不干净了。
//!
//! # ⛔ 这一层的两条纪律（⛔ 不分 GET / POST）
//!
//! 1. **密钥 / 签名不进 `argv`**（`ps` 看得见）—— 走 0600 的 curl 配置、用完即删
//! 2. **打印响应体一律过 [`redact`]** —— 预签名 URL **本身就是凭据**
//!
//! ⭐ 见 [02-密钥与安全](../../../cmemory/02-密钥与安全.md)。

use std::io::{BufRead, BufReader, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

// ─────────────────────────── 传输层 ───────────────────────────

/// 发一个 POST，把响应**按行**交回来。
///
/// ⭐ **抽成 trait 是为了可测**：测试塞一个"重放录制好的 SSE"的实现进去，
///    于是整个客户端**不联网、不用密钥**就能验（同 `fake` 那个路子）。
///
/// ⚠️ 名字是 `post_lines` 不是 `post_sse` —— 因为它**不止给 SSE 用**：
///    `examples/measure.rs` 拿它打**任意**端点和**任意**请求体
///    （量 TTS、量图片输入那些都靠它）。⛔ 它只管"发出去、把回来的行给我"。
pub trait Transport {
    fn post_lines(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: &str,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<(), String>;

    /// GET 下来整块字节。
    ///
    /// ⚠️ 它是给**预签名 URL** 用的（TTS 回来那个）：那种 URL **自带签名、不需要鉴权**。
    /// ⛔ 但那个 URL **本身就是凭据** —— 实现里**不许把它放进 `argv`**
    ///    （`ps` 看得见），走 0600 的配置文件、用完即删。
    ///    ⭐ 这条纪律**不分 GET / POST**。
    ///
    /// ⚠️ 当初它是 `tts.rs` 里一个自由函数 —— 🧪 写判据时才发现**测试拦不住它**
    ///    （它会真去起 curl）。搬进 trait 之后，测试塞一个假传输就拦住了。
    fn get(&self, url: &str) -> Result<Vec<u8>, String>;
}

/// 真传输：`curl`。
#[derive(Debug, Clone)]
pub struct CurlTransport {
    pub curl: String,
    pub timeout_s: u32,
}

impl Default for CurlTransport {
    fn default() -> Self {
        Self { curl: "curl".to_string(), timeout_s: 120 }
    }
}

impl Transport for CurlTransport {
    fn post_lines(
        &self,
        url: &str,
        headers: &[(&str, String)],
        body: &str,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        let dir = scratch_dir()?;
        let result = self.run_in(&dir, url, headers, body, on_line);
        // ⚠️ 无论成败都清掉（里面可能有密钥）
        let _ = std::fs::remove_dir_all(&dir);
        result
    }

    fn get(&self, url: &str) -> Result<Vec<u8>, String> {
        use std::io::Write as _;
        use std::os::unix::fs::OpenOptionsExt;

        let dir = scratch_dir()?;
        let conf = dir.join("get.conf");
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&conf)
            .map_err(|e| format!("写不了 {}：{e}", conf.display()))?;
        let body = format!("silent\nshow-error\nmax-time = {}\nurl = \"{}\"\n", self.timeout_s, conf_escape(url));
        f.write_all(body.as_bytes()).map_err(|e| format!("写配置失败：{e}"))?;
        drop(f);

        let out = std::process::Command::new(&self.curl).arg("--config").arg(&conf).output();
        // ⚠️ 无论成败都清掉（URL 里有签名）
        let _ = std::fs::remove_dir_all(&dir);

        let out = out.map_err(|e| format!("起不了 curl：{e}"))?;
        if !out.status.success() {
            return Err(format!("下载失败：{}", String::from_utf8_lossy(&out.stderr).trim()));
        }
        Ok(out.stdout)
    }
}

impl CurlTransport {
    fn run_in(
        &self,
        dir: &Path,
        url: &str,
        headers: &[(&str, String)],
        body: &str,
        on_line: &mut dyn FnMut(&str),
    ) -> Result<(), String> {
        let body_path = dir.join("body.json");
        let conf_path = dir.join("curl.conf");
        write_private(&body_path, body)?;

        // ⚠️ 密钥在这个文件里，不在 argv 里。
        let mut conf = String::new();
        conf.push_str(&format!("url = \"{}\"\n", conf_escape(url)));
        conf.push_str(&format!("data-binary = \"@{}\"\n", body_path.display()));
        conf.push_str("request = \"POST\"\n");
        conf.push_str("silent\nshow-error\nno-buffer\nfail-with-body\n");
        conf.push_str(&format!("max-time = {}\n", self.timeout_s));
        for (k, v) in headers {
            conf.push_str(&format!("header = \"{}: {}\"\n", conf_escape(k), conf_escape(v)));
        }
        write_private(&conf_path, &conf)?;

        let mut child = Command::new(&self.curl)
            .arg("--config")
            .arg(&conf_path)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("起不了 curl（{}）：{e}", self.curl))?;

        // 流式：一边到一边交出去，⛔ 不攒完再处理
        if let Some(stdout) = child.stdout.take() {
            for line in BufReader::new(stdout).lines() {
                let line = line.map_err(|e| format!("读 curl 输出失败：{e}"))?;
                on_line(&line);
            }
        }

        let out = child.wait_with_output().map_err(|e| format!("等 curl 失败：{e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            return Err(format!(
                "curl 退出码 {}：{}",
                out.status.code().unwrap_or(-1),
                err.trim()
            ));
        }
        Ok(())
    }
}

/// 一个只有自己能进的临时目录（`0700`）。
fn scratch_dir() -> Result<PathBuf, String> {
    use std::os::unix::fs::DirBuilderExt;
    let base = std::env::temp_dir();
    for n in 0..100 {
        let p = base.join(format!("agentd-{}-{}", std::process::id(), n));
        match std::fs::DirBuilder::new().mode(0o700).create(&p) {
            Ok(()) => return Ok(p),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("建不了临时目录 {}：{e}", p.display())),
        }
    }
    Err("临时目录名字用完了".to_string())
}

/// 写一个 `0600` 的文件（里面有密钥，⛔ 不许别人读）。
fn write_private(path: &Path, text: &str) -> Result<(), String> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut f = std::fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| format!("写不了 {}：{e}", path.display()))?;
    f.write_all(text.as_bytes()).map_err(|e| format!("写 {} 失败：{e}", path.display()))
}

/// curl 配置文件的值要转义 `\` 和 `"`。
fn conf_escape(s: &str) -> String {
    s.replace('\\', "\\\\").replace('"', "\\\"")
}

/// 读一个环境变量。⚠️ **空串不算"设了"** —— 否则 `export LLM_MODEL=` 会把模型名清空。
pub fn env_or_none(name: &str) -> Option<String> {
    match std::env::var(name) {
        Ok(v) if !v.trim().is_empty() => Some(v.trim().to_string()),
        _ => None,
    }
}

/// ⛔ **把响应里的预签名 URL 抹掉再打印。**
///
/// ## 为什么这不是"过度小心"
///
/// 🧪 2026-12-06 实测：TTS 回来的是这么一个东西 ——
///
/// ```text
/// "url":"http://dashscope-result-bj.oss-cn-beijing.aliyuncs.com/…/xxx.wav\
///         ?Expires=…&OSSAccessKeyId=…&Signature=…"
/// ```
///
/// ⚠️ 那个 URL **本身就是凭据**：谁拿到它，谁就能下那个文件（在过期之前）。
/// ⛔ 打进终端、贴进聊天、存进日志 —— 每一样都是泄露。
///
/// ⭐ 所以**打印响应体走过这里**：只把查询串换掉，路径留着
///    （路径能看出"是哪个桶、哪个文件"，那部分不是秘密）。
///
/// ⚠️ 这是**粗粒度**的：它把所有 `http(s)://…?…` 的查询串都抹了。
///    宁可多抹一点，也不要漏掉一个签名。
pub fn redact(text: &str) -> String {
    const MARK: &str = "?<查询串已隐去：里面有签名，那是凭据>";
    let mut out = String::with_capacity(text.len() + 16);
    for line in text.lines() {
        let url_at = line.find("https://").or_else(|| line.find("http://"));
        match url_at.and_then(|u| line[u..].find('?').map(|q| u + q)) {
            Some(q) => {
                let tail = &line[q + 1..];
                // 查询串到引号（JSON 里）或行尾为止
                let end = tail.find('"').unwrap_or(tail.len());
                out.push_str(&line[..q]);
                out.push_str(MARK);
                out.push_str(&tail[end..]);
            }
            None => out.push_str(line),
        }
        out.push('\n');
    }
    out
}

// ─────────── ⭐ 端点形状的换算（从 `tts.rs` 搬来的）───────────
//
// ⚠️ 它看着像「嗓子的事」，其实是**传输层**的事：两套 URL 只差一段路径。
//    🧪 体检抓到的：asr 也要用它，而它住在 tts 里 ⇒ asr 被迫依赖 tts。
//    ⭐ 判据：--features asr 单独开**编得过**。

/// 兼容端点 → **原生**端点。
///
/// ⚠️ 两套 URL 只差一段路径：`…/compatible-mode/v1` ↔ `…/api/v1`。
///    看着像小事，🧪 但走错那一段就是 **404**（`/audio/speech` 那次栽的就是这个形状）。
pub fn native_base(compatible: &str) -> String {
    compatible.trim_end_matches('/').replace("/compatible-mode/v1", "/api/v1")
}
