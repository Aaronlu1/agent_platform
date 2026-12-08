//! **WebSocket 协议**（RFC 6455）—— 只管"帧怎么编、怎么解"，⛔ 不碰网络。
//!
//! ## ⭐ 来源与许可（2026-12-08 抄来的 · **用户定的 B1**）
//!
//! | | |
//! |---|---|
//! | **抄自** | `radxa_platform/core/src/ws.rs`（🧪 561 行 · **15 条测试** · 含自写的 SHA-1） |
//! | **作者** | ⭐ **同一个人**（两个仓库都是他的） |
//! | **许可** | ⭐ **按 MIT 再许可**（用户 2026-12-08 定的 **B1**） —— ⛔ 那份**不带 GPL** 进来 |
//!
//! ⚠️⚠️ **为什么这件事要写在文件里**：本仓库 README 的 License 那节写着
//!    「哪段代码是从 GPL 那边抄的」那条判据 —— ⭐ 而"抄没抄"**没有机械判据**，
//!    只能靠人记得 ⇒ **每一份抄来的文件都必须在文件头写明来源**。
//!    （🔁 上游那份的来源是"自己写"：它自己的注释写着「为什么自己写：`webd` 是零依赖的…」。）
//!
//! ## ⚠️⚠️ 本仓库**改过**的地方（⛔ 不是整份照抄）
//!
//! 那边是**服务端**（板子上那个 `webd`），我们这边是**客户端**（连千问的 realtime）——
//! ⭐ **方向整个反过来**，而 RFC 对两个方向的规矩正好相反：
//!
//! | | 服务端（上游） | **客户端（我们）** |
//! |---|---|---|
//! | 收到帧 | ⛔ **必须带掩码**，不带就报错 | ⛔ **不许带掩码**，带了就报错 |
//! | 发出去的帧 | ⛔ **不许带掩码** | ⛔ **必须带掩码** |
//!
//! ⇒ 所以 [`Decoder`] **默认是"客户端视角"**（`Decoder::new()`），
//!    上游那套服务端判据用 [`Decoder::as_server()`]。
//!    ⚠️ 改动处都标了 `⚠️ 本仓库改过`；**其余是逐行抄来的**。
//!
//! ## ⭐ 为什么这一层住 `core/`
//!
//! 它**在宿主机上跑得完**（纯字节进、纯字节出）⇒ 帧的边界、掩码、分片、超长
//! 这些**最容易写错的地方能单测**，不用上板、不用联网。🔁 同上游的理由。
//!
//! ## 我们这边要守的规矩（RFC 6455，⛔ 违反哪条都会被对端判成协议错误）
//!
//! ① 我们发出去的帧**必须带掩码**；收到的（服务端的）**不许带掩码**
//! ② **控制帧**（ping/pong/close）不许分片，载荷 ≤ 125 字节
//! ③ `RSV1/2/3` 必须是 0（我们不协商任何扩展）
//! ④ 长度有三种编法：≤125 直接写、126 → 后跟 u16、127 → 后跟 u64
//!
//! ⚠️ **握手那两个头里不该有"外部世界的事实"**（鉴权头由调用方加，见 [`handshake_request`]）——
//!    这是本仓库那条 A 判据（`tools/check-layers.sh`）要求的：core 不认识网络、不认识密钥。

/// RFC 6455 §1.3 钉死的那个 GUID（拼在 client key 后面再 SHA-1）
pub const WS_GUID: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// 一条消息的**上限**。超过就报错，**不是**继续吃到内存满。
///
/// ⭐ 这是"**稳定**"的一部分：一条畸形/恶意的长度字段不能把进程拖垮。
///    （⚠️ 上游的载荷是"一行 key=value"，我们的载荷是 JSON 事件 + **音频**，
///      所以这里比上游更需要它 —— 但 1 MiB 对"一句话的音频"也够。）
pub const MAX_MESSAGE: usize = 1 << 20;

/// 解析/校验失败。
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum WsError {
    /// `RSV1/2/3` 不是 0（我们不协商任何扩展）
    ReservedBits,
    /// ⚠️ **本仓库改过**：原来叫 `NotMasked`（"客户端帧没带掩码"）——
    /// 现在是**两个方向共用**：收到的帧**掩码位和本端身份不符**
    /// （我们这边：**服务端发来的带了掩码**）。
    WrongMask,
    /// 控制帧不许分片
    FragmentedControl,
    /// 控制帧载荷 > 125
    ControlTooLong,
    /// 长度超过 [`MAX_MESSAGE`]
    TooLarge,
    /// 不认识的 opcode
    BadOpcode(u8),
    /// 文本帧不是合法 UTF-8
    BadUtf8,
    /// 分片序列乱了（没开头就收到 continuation）
    BadFragment,
}

/// 一端在协议里的**身份** —— ⚠️ 它决定"收到的帧该不该带掩码"（RFC 5.1）。
#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Side {
    /// ⭐ **我们这边**：收到的（服务端发的）**不许带掩码**；发出去的**必须带**
    Client,
    /// 上游那边（板子上的服务端）：收到的**必须带掩码**；发出去的**不许带**
    Server,
}

/// 一个 WebSocket 帧（我们关心的那几种）。
#[derive(Debug, PartialEq, Eq, Clone)]
pub enum Frame {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong(Vec<u8>),
    /// 关闭，带状态码和原因（RFC 的 close 帧载荷就是这个）
    Close(u16, String),
}

impl Frame {
    /// 关帧的状态码（close 里没有载荷时按 RFC 当 1005 "没状态"）
    pub fn close_code(&self) -> u16 {
        match self {
            Frame::Close(c, _) => *c,
            _ => 1005,
        }
    }
    fn opcode(&self) -> u8 {
        match self {
            Frame::Text(_) => 0x1,
            Frame::Binary(_) => 0x2,
            Frame::Close(..) => 0x8,
            Frame::Ping(_) => 0x9,
            Frame::Pong(_) => 0xA,
        }
    }
    fn payload(&self) -> Vec<u8> {
        match self {
            Frame::Text(s) => s.as_bytes().to_vec(),
            Frame::Binary(b) | Frame::Ping(b) | Frame::Pong(b) => b.clone(),
            Frame::Close(code, reason) => {
                let mut v = code.to_be_bytes().to_vec();
                v.extend_from_slice(reason.as_bytes());
                v
            }
        }
    }
    // ⚠️ 上游在 2026-12-04 删掉过一个 `fn is_control`（"一次都没被调用过"）——
    //    ⛔ 一个没人用的"判据"比没有更坏。这边也不加回来。
}

/// **服务端 → 客户端**：编码一个帧。⚠️ **不带掩码**（RFC：服务端不许加掩码）。
///
/// ⚠️ 我们这边是客户端 ⇒ 这个函数**只在测试里用**（造"服务端发来的帧"）。
pub fn encode(f: &Frame) -> Vec<u8> {
    encode_maybe_masked(f, None)
}

/// **客户端 → 服务端**：编码一个**带掩码**的帧。⭐ **我们发东西就走它**。
///
/// ⚠️ 掩码**不是为了保密**（RFC 5.3 原话：是防"代理被缓存投毒"）——
///    所以那个 `mask` 用固定值也**协议合法**；⭐ 但真实一点更好（见 [`nonce`]）。
pub fn encode_client(f: &Frame, mask: [u8; 4]) -> Vec<u8> {
    encode_maybe_masked(f, Some(mask))
}

/// ⭐ **一个 4 字节掩码键**（客户端发帧必须现取一个）。
///
/// ⚠️ 为什么它在这儿（`core` 是纯逻辑、⛔ 不碰外部世界）：这个函数**只做算术**，
///    ⛔ 不读设备、不读时间 —— 调用方（`device`）把"真随机"或"能变的数"喂进来。
/// 🧪 桩：`nonce([u8;4])` —— 见它自己的注释。
pub fn nonce(seed: [u8; 4]) -> [u8; 4] {
    // ⚠️ RFC 只要求"**不可预测**"（SHOULD），⛔ 不要求密码学强度。
    //    我们把它搅一下：掩码用途是防缓存投毒，不是防谁**读出**内容（内容本来就是明文协议）。
    // ⭐ 想更随机：`device` 读 `/dev/urandom` 再喂进来。
    let mut out = seed;
    out[0] ^= seed[3].wrapping_add(0x9E);
    out[1] = out[1].wrapping_add(0x37);
    out[2] ^= out[1].rotate_left(3);
    out[3] = out[3].wrapping_add(out[0]);
    out
}

fn encode_maybe_masked(f: &Frame, mask: Option<[u8; 4]>) -> Vec<u8> {
    let payload = f.payload();
    let mut out = Vec::with_capacity(payload.len() + 14);
    out.push(0x80 | f.opcode()); // FIN=1（我们不分片发）
    let mbit = if mask.is_some() { 0x80u8 } else { 0 };
    match payload.len() {
        n if n <= 125 => out.push(mbit | n as u8),
        n if n <= 0xFFFF => {
            out.push(mbit | 126);
            out.extend_from_slice(&(n as u16).to_be_bytes());
        }
        n => {
            out.push(mbit | 127);
            out.extend_from_slice(&(n as u64).to_be_bytes());
        }
    }
    match mask {
        Some(m) => {
            out.extend_from_slice(&m);
            for (i, b) in payload.iter().enumerate() {
                out.push(b ^ m[i % 4]);
            }
        }
        None => out.extend_from_slice(&payload),
    }
    out
}

/// 解帧的**进行中状态**：分片要跨帧拼起来，所以要留一点状态。
pub struct Decoder {
    /// ⚠️ **本仓库改过**：加了这个字段（上游只有 `frag`）——
    /// 收到的帧该不该带掩码，由本端身份定（RFC 5.1）。
    side: Side,
    /// 分片消息拼到一半的内容（`Some` = 正在拼）
    frag: Option<(u8, Vec<u8>)>, // (opcode, 累计载荷)
}

// ⚠️ 本仓库改过：⛔ 不再 `derive(Default)` —— 默认身份是**客户端**（我们这边），
//    而 `derive` 只会给 `Side` 一个"零值"，那等于没说清自己是谁。
impl Default for Decoder {
    fn default() -> Self {
        Self::new()
    }
}

impl Decoder {
    /// ⭐ **客户端视角**（我们这边）：收到的帧**不许带掩码**（带了就 [`WsError::WrongMask`]）。
    ///
    /// ⚠️ 这个默认和上游**反着**（那边默认是服务端）—— 见本文件开头的"改过的地方"。
    pub fn new() -> Self {
        Self { side: Side::Client, frag: None }
    }

    /// 服务端视角（上游那套判据用）：收到的帧**必须带掩码**。
    pub fn as_server() -> Self {
        Self { side: Side::Server, frag: None }
    }

    /// 从 `buf` 里**尽力**取一个完整的帧。
    ///
    /// * `Ok(None)` —— 还不够一个完整帧（**继续读**，`buf` 里的字节原样留着）
    /// * `Ok(Some(f))` —— 取到了，**已从 `buf` 里消费掉**那些字节
    /// * `Err(e)` —— 协议错误（调用方应该回一个 close 然后断开）
    ///
    /// ⚠️⚠️ **"没读全"和"读错了"必须分开**（这个仓库反复踩的那条）：
    ///    前者是 `Ok(None)`（正常，等着就行），后者是 `Err`（**不能当没事**）。
    pub fn decode(&mut self, buf: &mut Vec<u8>) -> Result<Option<Frame>, WsError> {
        if buf.len() < 2 {
            return Ok(None);
        }
        let b0 = buf[0];
        let fin = b0 & 0x80 != 0;
        if b0 & 0x70 != 0 {
            return Err(WsError::ReservedBits);
        }
        let opcode = b0 & 0x0F;
        let masked = buf[1] & 0x80 != 0;
        // ① **掩码位要和本端身份相符**（RFC 5.1）——⚠️ 本仓库改过（上游只判"必须带"）
        let want_masked = self.side == Side::Server;
        if masked != want_masked {
            return Err(WsError::WrongMask);
        }
        let len7 = (buf[1] & 0x7F) as usize;
        let mut off = 2;
        let payload_len: usize = match len7 {
            126 => {
                if buf.len() < off + 2 {
                    return Ok(None);
                }
                let v = u16::from_be_bytes([buf[off], buf[off + 1]]) as usize;
                off += 2;
                v
            }
            127 => {
                if buf.len() < off + 8 {
                    return Ok(None);
                }
                let mut a = [0u8; 8];
                a.copy_from_slice(&buf[off..off + 8]);
                let v = u64::from_be_bytes(a);
                off += 8;
                if v > MAX_MESSAGE as u64 {
                    return Err(WsError::TooLarge);
                }
                v as usize
            }
            n => n,
        };
        if payload_len > MAX_MESSAGE {
            return Err(WsError::TooLarge);
        }
        let is_control = opcode & 0x08 != 0;
        // ② 控制帧不许分片、载荷 ≤ 125
        if is_control {
            if !fin {
                return Err(WsError::FragmentedControl);
            }
            if payload_len > 125 {
                return Err(WsError::ControlTooLong);
            }
        }
        // ⚠️ 名字叫 `payload_at` 而**不是** `head` —— 🧪 D 判据（core 里不许有形态名词）
        //    第一版就叫 `head`，它**当场报红**（`head` 在"身体部位"那张表里）。
        //    ⭐ 那是**假红**，而修法是**把代码写清楚**（⛔ 不是把规则放松）：
        //    一个笨规则才靠得住，所以**改名字**。
        let payload_at = if want_masked { off + 4 } else { off };
        if buf.len() < payload_at + payload_len {
            return Ok(None); // 还没读全（掩码键 4 字节 + 载荷）
        }
        // ⚠️ 本仓库改过：掩码键只在"服务端视角"时才吃这 4 个字节
        let mut payload = buf[payload_at..payload_at + payload_len].to_vec();
        if want_masked {
            let mask = [buf[off], buf[off + 1], buf[off + 2], buf[off + 3]];
            for (i, b) in payload.iter_mut().enumerate() {
                *b ^= mask[i % 4];
            }
        }
        buf.drain(..payload_at + payload_len);

        // ③ 控制帧：直接交付（可以插在分片中间）
        match opcode {
            0x8 => {
                let (code, reason) = if payload.len() >= 2 {
                    (
                        u16::from_be_bytes([payload[0], payload[1]]),
                        String::from_utf8_lossy(&payload[2..]).to_string(),
                    )
                } else {
                    (1005, String::new())
                };
                return Ok(Some(Frame::Close(code, reason)));
            }
            0x9 => return Ok(Some(Frame::Ping(payload))),
            0xA => return Ok(Some(Frame::Pong(payload))),
            _ => {}
        }

        // ④ 数据帧：可能分片
        match opcode {
            0x0 => {
                // continuation：必须有一个开了头的分片
                let (op, mut acc) = self.frag.take().ok_or(WsError::BadFragment)?;
                acc.extend_from_slice(&payload);
                if acc.len() > MAX_MESSAGE {
                    return Err(WsError::TooLarge);
                }
                if fin {
                    return self.finish(op, acc).map(Some);
                }
                self.frag = Some((op, acc));
                Ok(None)
            }
            0x1 | 0x2 => {
                if self.frag.is_some() {
                    return Err(WsError::BadFragment); // 上一段还没拼完又来一个开头
                }
                if fin {
                    return self.finish(opcode, payload).map(Some);
                }
                self.frag = Some((opcode, payload));
                Ok(None)
            }
            other => Err(WsError::BadOpcode(other)),
        }
    }

    fn finish(&self, opcode: u8, payload: Vec<u8>) -> Result<Frame, WsError> {
        match opcode {
            0x1 => String::from_utf8(payload).map(Frame::Text).map_err(|_| WsError::BadUtf8),
            _ => Ok(Frame::Binary(payload)),
        }
    }
}

// ── 握手 ────────────────────────────────────────────────────────────

/// 算出 `Sec-WebSocket-Accept`：`base64(sha1(client_key + GUID))`。
///
/// 🧪 RFC 6455 §1.3 那个例子钉在测试里：
///    `dGhlIHNhbXBsZSBub25jZQ==` → `s3pPLMBiTxaQ9kYGzzhZRbK+xOo=`
///
/// ⭐ 客户端拿它**验**服务端回的 `sec-websocket-accept`（见 [`verify_accept`]）——
///    🧪 2026-12-08 实测：千问那个 realtime 端点**正是**按 RFC 回的（对上了）。
pub fn accept_key(client_key: &str) -> String {
    let mut s = String::with_capacity(client_key.len() + WS_GUID.len());
    s.push_str(client_key);
    s.push_str(WS_GUID);
    b64_encode(&sha1(s.as_bytes()))
}

/// ⭐ **验服务端的回话**：它给的 `Sec-WebSocket-Accept` 对不对。
///
/// ⚠️ 这条判据是**客户端独有的**（服务端算、客户端验）—— 上游那边没有它。
pub fn verify_accept(client_key: &str, accept_header: &str) -> bool {
    accept_key(client_key) == accept_header.trim()
}

/// ⭐ **拼握手请求**（客户端那份）—— ⛔ **不带鉴权头**。
///
/// ⚠️⚠️ 为什么鉴权不在这儿：那是"**外部世界的事实**"（本仓库 A 判据：core 不认识网络、
///    不认识密钥）⇒ 由调用方（`device`）通过 `extra` 加进来。
///    这样 `core` 里连那个头的名字都不出现。
///
/// ⚠️ `key` 是那个 16 字节 nonce 的 base64（⛔ 不在这儿生成 —— core 是纯逻辑，见 [`nonce`]）。
pub fn handshake_request(host: &str, path: &str, key: &str, extra: &[(&str, &str)]) -> String {
    let mut s = String::new();
    s.push_str(&format!("GET {path} HTTP/1.1\r\n"));
    s.push_str(&format!("Host: {host}\r\n"));
    s.push_str("Upgrade: websocket\r\n");
    s.push_str("Connection: Upgrade\r\n");
    s.push_str(&format!("Sec-WebSocket-Key: {key}\r\n"));
    s.push_str("Sec-WebSocket-Version: 13\r\n");
    for (k, v) in extra {
        s.push_str(&format!("{k}: {v}\r\n"));
    }
    s.push_str("\r\n");
    s
}

// ── SHA-1（`std` 里没有，自己写；有 RFC 向量钉着）────────────────────

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut h: [u32; 5] = [0x6745_2301, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    let mut msg = data.to_vec();
    let bitlen = (data.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bitlen.to_be_bytes());

    for chunk in msg.chunks(64) {
        let mut w = [0u32; 80];
        for i in 0..16 {
            w[i] = u32::from_be_bytes([chunk[i * 4], chunk[i * 4 + 1], chunk[i * 4 + 2], chunk[i * 4 + 3]]);
        }
        for i in 16..80 {
            w[i] = (w[i - 3] ^ w[i - 8] ^ w[i - 14] ^ w[i - 16]).rotate_left(1);
        }
        let (mut a, mut b, mut c, mut d, mut e) = (h[0], h[1], h[2], h[3], h[4]);
        for (i, wi) in w.iter().enumerate() {
            let (f, k) = match i {
                0..=19 => ((b & c) | ((!b) & d), 0x5A82_7999u32),
                20..=39 => (b ^ c ^ d, 0x6ED9_EBA1),
                40..=59 => ((b & c) | (b & d) | (c & d), 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let tmp = a.rotate_left(5).wrapping_add(f).wrapping_add(e).wrapping_add(k).wrapping_add(*wi);
            e = d;
            d = c;
            c = b.rotate_left(30);
            b = a;
            a = tmp;
        }
        h[0] = h[0].wrapping_add(a);
        h[1] = h[1].wrapping_add(b);
        h[2] = h[2].wrapping_add(c);
        h[3] = h[3].wrapping_add(d);
        h[4] = h[4].wrapping_add(e);
    }
    let mut out = [0u8; 20];
    for i in 0..5 {
        out[i * 4..i * 4 + 4].copy_from_slice(&h[i].to_be_bytes());
    }
    out
}

/// 标准 base64（带 `=` 填充）。
///
/// ⚠️ 本工程 `device::b64` 那边**也有**一份（编/解都有）—— 两份**不是漂**：
///    `core` 是**零依赖**的，⛔ 不能反过来依赖 `device`（那是反向依赖，C 判据会红）。
///    ⭐ 而这一份只服务握手那一步（`Sec-WebSocket-Accept` + 那个 nonce）。
pub fn b64_encode(b: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(b.len().div_ceil(3) * 4);
    for c in b.chunks(3) {
        let x = ((c[0] as u32) << 16) | ((*c.get(1).unwrap_or(&0) as u32) << 8) | (*c.get(2).unwrap_or(&0) as u32);
        out.push(T[((x >> 18) & 63) as usize] as char);
        out.push(T[((x >> 12) & 63) as usize] as char);
        out.push(if c.len() > 1 { T[((x >> 6) & 63) as usize] as char } else { '=' });
        out.push(if c.len() > 2 { T[(x & 63) as usize] as char } else { '=' });
    }
    out
}

// ─────────────────────────── 判据 ───────────────────────────
//
// ⚠️ 这一组**大部分是从上游抄来的**（15 条里抄了 13 条），
//    ⭐ 抄过来的那些**逐条改过一处**：解帧用 `Decoder::as_server()`（上游是服务端视角）。
//    ⭐ 新加的是"客户端这边"那几条（方向反了 + 握手）。

#[cfg(test)]
mod tests {
    use super::*;

    fn hex(b: &[u8]) -> String {
        b.iter().map(|x| format!("{x:02x}")).collect()
    }

    #[test]
    fn sha1_对上_rfc_的向量() {
        assert_eq!(hex(&sha1(b"")), "da39a3ee5e6b4b0d3255bfef95601890afd80709");
        assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
        // 56 字节那条专门试"补位要跨块"（长度刚好卡在 56）
        assert_eq!(
            hex(&sha1(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq")),
            "84983e441c3bd26ebaae4aa1f95129e5e54670f1"
        );
        // 一百万个 'a'（RFC 那条长的）—— 确认跨很多块也对
        assert_eq!(hex(&sha1(&vec![b'a'; 1_000_000])), "34aa973cd4c4daa4f61eeb2bdbad27316534016f");
    }

    #[test]
    fn base64_编码对() {
        assert_eq!(b64_encode(b""), "");
        assert_eq!(b64_encode(b"f"), "Zg==");
        assert_eq!(b64_encode(b"fo"), "Zm8=");
        assert_eq!(b64_encode(b"foo"), "Zm9v");
        assert_eq!(b64_encode(b"foob"), "Zm9vYg==");
        assert_eq!(b64_encode(b"fooba"), "Zm9vYmE=");
        assert_eq!(b64_encode(b"foobar"), "Zm9vYmFy");
    }

    /// ⭐ 握手那一句：**RFC 6455 §1.3 的原例子**。
    /// 键不对 = 对端直接拒绝连接，而且报错很难看出是这儿。
    #[test]
    fn 握手_accept_key_对上_rfc_的例子() {
        assert_eq!(accept_key("dGhlIHNhbXBsZSBub25jZQ=="), "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=");
    }

    // ───────────────── ⭐ 新加：**客户端这边**（方向反了）─────────────────

    #[test]
    fn 客户端收到的帧不许带掩码() {
        // ⚠️ 这条是**和上游反着**的那条：服务端 → 客户端的帧**不许**带掩码，
        //    带了就是协议错（⛔ 不能当没事继续读）
        let mut d = Decoder::new();
        let masked = encode_client(&Frame::Text("x".into()), [1, 2, 3, 4]);
        assert_eq!(d.decode(&mut masked.clone()), Err(WsError::WrongMask), "带掩码的入帧该被拒");
        // ⭐ 而同一个帧、服务端视角（上游那套）⇒ 正常收下
        let mut s = Decoder::as_server();
        assert_eq!(s.decode(&mut masked.clone()).unwrap(), Some(Frame::Text("x".into())));
    }

    #[test]
    fn 客户端发出去的帧必须带掩码() {
        // ⭐ 我们发东西走 encode_client ⇒ 掩码位必须是 **0x80**（⛔ 不带就是协议错）
        // ⚠️ 🧪 这条判据我自己先写错过一次（写成 `== 1`，那是把"位"当成了"布尔"）——
        //    第 2 字节是 `0x80 | 长度`，短载荷时它等于 0x8C 这种，⛔ **不是 1**。
        let wire = encode_client(&Frame::Text("你要听话".into()), [9, 8, 7, 6]);
        assert_eq!(wire[1] & 0x80, 0x80, "客户端帧必须带掩码位");
        assert_eq!(wire[1] & 0x7f, 12, "载荷 12 字节（4 个汉字 × 3）");
        // ⛔ 而服务端那条**不许**带：同一个载荷，两位不一样
        let srv = encode(&Frame::Text("你要听话".into()));
        assert_eq!(srv[1] & 0x80, 0, "服务端帧不许带掩码位");
    }

    #[test]
    fn 服务端发来的帧_我们解得开() {
        // ⭐ 这是**我们真正要用的那条**：对面（realtime 端点）发来的 `session.created`
        let f = Frame::Text(r#"{"type":"session.created"}"#.into());
        let wire = encode(&f); // 服务端编码（不带掩码）
        let mut d = Decoder::new();
        // ⚠️ 🧪 这条判据我自己也先写错过一次：**解的是 clone**，却去断言"原件空了" ⇒
        //    假红。⭐ 判据里的**借用/克隆**和**常量**一样容易写错。
        let mut b = wire;
        assert_eq!(d.decode(&mut b).unwrap(), Some(f), "该解出一个帧");
        assert!(b.is_empty(), "解完之后 buf 要真的空");
        assert!(d.decode(&mut b).unwrap().is_none(), "空了之后再解：没数据（不是错）");
    }

    #[test]
    fn 我们发的内容_服务端视角解得开() {
        // ⭐ 反向验一遍：我们 encode_client 出来的字节，用**服务端视角**解 = 同一句话
        //    （⇒ 掩码加对了；⛔ 掩错了这里会出乱码）
        let f = Frame::Text("你好，我是小小白。".into());
        let wire = encode_client(&f, nonce([1, 2, 3, 4]));
        let mut d = Decoder::as_server();
        assert_eq!(d.decode(&mut wire.clone()).unwrap(), Some(f.clone()));
        assert_eq!(wire[1] & 0x80, 0x80, "已验过：带掩码位");
        assert!(wire.len() > 6, "掩码键占 4 字节");
    }

    #[test]
    fn 握手请求_形状对_而且不带鉴权头() {
        let req = handshake_request("example.invalid", "/api-ws/v1/realtime?model=x", "KEYKEYKEY", &[]);
        assert!(req.starts_with("GET /api-ws/v1/realtime?model=x HTTP/1.1\r\n"), "{req}");
        for h in [
            "Host: example.invalid\r\n",
            "Upgrade: websocket\r\n",
            "Connection: Upgrade\r\n",
            "Sec-WebSocket-Key: KEYKEYKEY\r\n",
            "Sec-WebSocket-Version: 13\r\n",
        ] {
            assert!(req.contains(h), "少了这个头 {h}\n{req}");
        }
        assert!(req.ends_with("\r\n\r\n"), "请求头要以空行收尾：{req:?}");
        // ⛔ core 里**不许出现那个鉴权头**（A 判据扫的就是它 —— 连名字都不许有）
        assert!(!req.to_lowercase().contains("authorization"), "⛔ core 里不许有鉴权头");
        // ⭐ 而调用方（`device`）**能**把额外头塞进来 —— 这里用**中性名字**验通路，
        //    ⛔ 不在这儿写出真那个头：写了 A 判据当场红（🚧 自测过这条纪律有用）
        let extra = handshake_request("h", "/p", "K", &[("X-Test", "v")]);
        assert!(extra.contains("X-Test: v\r\n"), "额外头要能塞进去：{extra}");
    }

    #[test]
    fn 验对端的回话_对不上就说不对() {
        let k = "dGhlIHNhbXBsZSBub25jZQ==";
        assert!(verify_accept(k, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo="));
        assert!(verify_accept(k, "  s3pPLMBiTxaQ9kYGzzhZRbK+xOo=  "), "两端空白该容忍");
        assert!(!verify_accept(k, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo=X"), "⛔ 错一个字符也不许过");
        assert!(!verify_accept(k, "s3pPLMBiTxaQ9kYGzzhZRbK+xOo"), "少了 = 也不许过");
    }

    // ───────────────── 下面这些是从上游抄来的（只改了 Decoder 视角）─────────────────

    #[test]
    fn 文本帧_来回一趟没变() {
        let f = Frame::Text("hello 世界".into());
        let masked = encode_client(&f, [1, 2, 3, 4]);
        let mut d = Decoder::as_server();
        let got = d.decode(&mut masked.clone()).unwrap().unwrap();
        assert_eq!(got, f);
        // ⚠️ 解完之后 buf 要**真的空**（不然下一帧会从残渣开始读）
        let mut b = masked;
        let _ = d.decode(&mut b).unwrap();
        assert!(b.is_empty());
    }

    /// ⭐⭐ **"没读全"必须是 `Ok(None)`，不是错** ——
    /// 网络上一个帧会分好几次到，这条错了就会"偶发地断连"。
    #[test]
    fn 一帧分几次喂进来也算得对() {
        let f = Frame::Text("分片喂进来也要认".into());
        let full = encode_client(&f, [9, 8, 7, 6]);
        for cut in 1..full.len() {
            let mut d = Decoder::as_server();
            let mut buf = full[..cut].to_vec();
            assert_eq!(d.decode(&mut buf).unwrap(), None, "只喂 {cut} 字节时不该出帧");
            buf.extend_from_slice(&full[cut..]);
            assert_eq!(d.decode(&mut buf).unwrap(), Some(f.clone()), "补齐后要出帧");
        }
    }

    #[test]
    fn 长度的三种编法都要对() {
        for n in [0usize, 1, 125, 126, 127, 300, 65535, 65536, 200_000] {
            let f = Frame::Binary(vec![0xAB; n]);
            let wire = encode_client(&f, [4, 3, 2, 1]);
            let mut d = Decoder::as_server();
            assert_eq!(d.decode(&mut wire.clone()).unwrap(), Some(f), "长度 {n} 出错");
        }
    }

    #[test]
    fn 服务端发的不许带掩码() {
        let wire = encode(&Frame::Text("x".into()));
        assert_eq!(wire[1] & 0x80, 0, "服务端帧不该带掩码位");
    }

    #[test]
    fn 客户端不带掩码要报错() {
        // 手工造一个"没掩码"的帧 —— ⚠️ 在**服务端视角**下这是错的
        let mut wire = vec![0x81u8, 0x03];
        wire.extend_from_slice(b"abc");
        let mut d = Decoder::as_server();
        assert_eq!(d.decode(&mut wire), Err(WsError::WrongMask));
    }

    #[test]
    fn 控制帧的规矩() {
        // ping ≤125 正常
        let mut d = Decoder::as_server();
        assert_eq!(
            d.decode(&mut encode_client(&Frame::Ping(b"hi".to_vec()), [0; 4])).unwrap(),
            Some(Frame::Ping(b"hi".to_vec()))
        );
        // 分片的控制帧 → 错
        let mut w = vec![0x09u8]; // FIN=0, opcode=9(ping)
        w.push(0x80 | 2);
        w.extend_from_slice(&[0, 0, 0, 0]);
        w.extend_from_slice(&[0, 0]);
        let mut d = Decoder::as_server();
        assert_eq!(d.decode(&mut w), Err(WsError::FragmentedControl));
        // 超长控制帧 → 错
        let mut w = vec![0x89u8, 0x80 | 126];
        w.extend_from_slice(&200u16.to_be_bytes());
        w.extend_from_slice(&[0, 0, 0, 0]);
        w.extend(std::iter::repeat_n(0, 200));
        let mut d = Decoder::as_server();
        assert_eq!(d.decode(&mut w), Err(WsError::ControlTooLong));
    }

    /// ⭐ 超长要**明确报错**，不是"慢慢吃到内存满" —— 这是"稳定"的一部分。
    #[test]
    fn 超长要报错不是吃内存() {
        let mut w = vec![0x82u8, 0x80 | 127];
        w.extend_from_slice(&(MAX_MESSAGE as u64 + 1).to_be_bytes());
        let mut d = Decoder::as_server();
        assert_eq!(d.decode(&mut w), Err(WsError::TooLarge));
    }

    #[test]
    fn rsv_位不为零要报错() {
        let mut w = vec![0xC1u8, 0x80 | 1, 0, 0, 0, 0, 0]; // RSV1=1
        let mut d = Decoder::as_server();
        assert_eq!(d.decode(&mut w), Err(WsError::ReservedBits));
    }

    /// ⭐ 分片：文本一条分两段发（我们自己的客户端不分片，但**别人的会**）。
    #[test]
    fn 分片的两段要拼成一条() {
        let mut d = Decoder::as_server();
        // 第一段：FIN=0, opcode=1(text), "he"
        let mut w = vec![0x01u8, 0x80 | 2];
        w.extend_from_slice(&[0, 0, 0, 0]);
        w.extend_from_slice(b"he");
        assert_eq!(d.decode(&mut w).unwrap(), None, "第一段不该出帧");
        // 第二段：FIN=1, opcode=0(continuation), "llo"
        let mut w2 = vec![0x80u8, 0x80 | 3];
        w2.extend_from_slice(&[0, 0, 0, 0]);
        w2.extend_from_slice(b"llo");
        assert_eq!(d.decode(&mut w2).unwrap(), Some(Frame::Text("hello".into())));
    }

    /// ⭐⭐ **控制帧可以插在分片中间**（RFC 允许）—— 拼到一半不能被打断逻辑。
    #[test]
    fn ping_可以插在分片中间() {
        let mut d = Decoder::as_server();
        let mut w = vec![0x01u8, 0x80 | 2];
        w.extend_from_slice(&[0, 0, 0, 0]);
        w.extend_from_slice(b"he");
        assert_eq!(d.decode(&mut w).unwrap(), None);
        // 中间来个 ping
        assert_eq!(
            d.decode(&mut encode_client(&Frame::Ping(b"".to_vec()), [0; 4])).unwrap(),
            Some(Frame::Ping(b"".to_vec()))
        );
        // 接着拼完
        let mut w2 = vec![0x80u8, 0x80 | 2];
        w2.extend_from_slice(&[0, 0, 0, 0]);
        w2.extend_from_slice(b"y!");
        assert_eq!(d.decode(&mut w2).unwrap(), Some(Frame::Text("hey!".into())));
    }

    /// 没开头就来 continuation → 错（不能当"半条消息"糊过去）
    #[test]
    fn 没开头就续帧要报错() {
        let mut w = vec![0x80u8, 0x80 | 1];
        w.extend_from_slice(&[0, 0, 0, 0]);
        w.extend_from_slice(b"x");
        let mut d = Decoder::as_server();
        assert_eq!(d.decode(&mut w), Err(WsError::BadFragment));
    }

    #[test]
    fn 文本帧不是_utf8_要报错() {
        let mut w = vec![0x81u8, 0x80 | 2];
        w.extend_from_slice(&[0, 0, 0, 0]);
        w.extend_from_slice(&[0xFF, 0xFE]);
        let mut d = Decoder::as_server();
        assert_eq!(d.decode(&mut w), Err(WsError::BadUtf8));
    }
}
