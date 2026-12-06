//! 最小的 WAV 读写 —— ⛔ **不引库**（同 `json` / `b64` 那三条理由）。
//!
//! ## ⭐ 它解决的是"**不转码**"这件事
//!
//! 浏览器录音有两个选择：
//!
//! | | 拿到什么 | 要不要转码 |
//! |---|---|---|
//! | `MediaRecorder` | **webm/opus**（或 mp4/aac） | ⚠️ **要** —— 而 WSL 上连 ffmpeg 都没有 |
//! | **Web Audio**（`AudioContext`） | ⭐ **裸 PCM** | ⭐ **不要** —— 套个 44 字节的头就是 wav |
//!
//! ⇒ 走第二条：**浏览器发裸 PCM，服务端套头**。
//!    🧪 而 ASR 那条路我们已经验过**收 wav**（见 `cmemory/03` 三·六）。
//!    ⭐ 于是整件事**不需要任何转码工具**。
//!
//! ## ⛔ 这一层不管什么
//!
//! 不做重采样、不做混音、不认压缩格式（mp3/flac 那些一律不碰）——
//! 我们只需要"把 PCM 包成 wav"和"从 wav 里取出 PCM"。

/// WAV 头固定 44 字节（**规范形式**：`RIFF`+`WAVE`+`fmt `+`data` 各一段，没有额外的块）。
pub const HEADER: usize = 44;

/// 把 **16 位单声道/多声道 PCM** 包成一个 wav。
///
/// ⚠️ `samples` 是**交织**的（多声道时 LRLR…）—— 和浏览器给的一致。
///
/// ⚠️ ⛔ **不做长度检查之外的猜测**：采样率、声道数、位深都是调用方给的。
///    它们填错的症状是"识别出来的话是乱的"（放慢了/加速了），
///    而那看起来像模型的问题，不像填参数的问题。
pub fn from_pcm16(samples: &[i16], sample_rate: u32, channels: u16) -> Vec<u8> {
    let channels = channels.max(1);
    let bits: u16 = 16;
    let block_align: u16 = channels * bits / 8;
    let byte_rate: u32 = sample_rate * u32::from(block_align);
    let data_len: u32 = (samples.len() * 2) as u32;

    let mut out = Vec::with_capacity(HEADER + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes()); // fmt 块长度（PCM 固定 16）
    out.extend_from_slice(&1u16.to_le_bytes()); // 格式 = 1（PCM）
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&sample_rate.to_le_bytes());
    out.extend_from_slice(&byte_rate.to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&bits.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// 从 wav 里读出来的东西。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Parsed {
    pub sample_rate: u32,
    pub channels: u16,
    /// PCM 数据在原始字节里的**起止**（半开区间）。
    pub data: std::ops::Range<usize>,
    /// ⚠️ **这个 wav 的尺寸字段是占位值**（见 [`parse`] 里那段）。
    pub size_placeholder: bool,
}

/// 读一个 **PCM wav** 的头。
///
/// ## ⚠️⚠️ 两个"真实世界不按规范来"的地方（🧪 都是撞出来的）
///
/// **1 · 尺寸字段可能是【占位值】**
///
/// 🧪 2026-12-06 实测：**TTS 回来的 wav 就是流式 wav** ——
/// 它的两个长度字段写的是 `0x7FFFFFBF` / `0x7FFFFF9B`，**比文件本身还大**
/// （编码时还不知道最终多长，就填个"很大"占位）。
///
/// ⇒ 声明长度**超出文件**时，**按"到文件末尾"算**，并把 [`Parsed::size_placeholder`] 立起来。
/// ⛔ 但**不静默** —— 那个标记就是"我知道它是占位值"，调用方能看见。
/// ⛔ 也**不一律当成到末尾**：只有真超出去才这样（正常的坏文件该报错）。
///
/// **2 · `fmt ` 和 `data` 之间可能夹着别的块**（`LIST`、`fact`…）
///
/// ⇒ 所以这里**按块往下走**，而不是硬按 44 字节偏移读
/// （硬读会在那些文件上读到**看起来对、其实错**的东西）。
///
/// ⛔ 我们只认 **PCM（格式 1）** —— 压缩格式明确报错，不肯瞎猜。
pub fn parse(bytes: &[u8]) -> Result<Parsed, String> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err("不是 wav（开头不是 RIFF/WAVE）".to_string());
    }

    let mut i = 12;
    let mut fmt: Option<(u16, u16, u32)> = None; // (格式, 声道, 采样率)
    while i + 8 <= bytes.len() {
        let id = &bytes[i..i + 4];
        let size = u32::from_le_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]) as usize;
        let body = i + 8;

        // ⚠️ 超出文件 ⇒ 占位值 ⇒ 按"到末尾"算（**记下来**，⛔ 不静默）
        let beyond = body + size > bytes.len();
        if beyond && id != b"data" {
            return Err(format!("块 {:?} 说它有 {size} 字节，但文件不够长", String::from_utf8_lossy(id)));
        }
        let end = if beyond { bytes.len() } else { body + size };

        match id {
            b"fmt " => {
                if size < 16 {
                    return Err("fmt 块太短".to_string());
                }
                let format = u16::from_le_bytes([bytes[body], bytes[body + 1]]);
                let channels = u16::from_le_bytes([bytes[body + 2], bytes[body + 3]]);
                let rate = u32::from_le_bytes([bytes[body + 4], bytes[body + 5], bytes[body + 6], bytes[body + 7]]);
                fmt = Some((format, channels, rate));
            }
            b"data" => {
                let Some((format, channels, sample_rate)) = fmt else {
                    return Err("data 块出现在 fmt 之前".to_string());
                };
                if format != 1 {
                    return Err(format!("只认 PCM（格式 1），这个是格式 {format} —— ⛔ 不去猜别的编码"));
                }
                return Ok(Parsed {
                    sample_rate,
                    channels,
                    data: body..end,
                    size_placeholder: beyond,
                });
            }
            _ => {}
        }
        // 块是**偶数字节对齐**的（奇数长度后面补一个 pad 字节）
        i = end + (size & 1);
    }
    Err("没找到 data 块".to_string())
}

/// 把 wav 里的 PCM 取成 `i16` 序列。
pub fn pcm16(bytes: &[u8]) -> Result<(Vec<i16>, u32, u16), String> {
    let p = parse(bytes)?;
    let raw = &bytes[p.data.clone()];
    // ⚠️ 末尾半个采样（奇数长度）**丢掉** —— 那不是一个完整的 16 位采�样，
    //    硬凑会读出一个噪声点（而且它只可能出现在文件被截断时）
    let samples = raw.as_chunks::<2>().0.iter().map(|c| i16::from_le_bytes(*c)).collect();
    Ok((samples, p.sample_rate, p.channels))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 头是_44_字节而且字段对得上() {
        let w = from_pcm16(&[0i16; 100], 24000, 1);
        assert_eq!(w.len(), HEADER + 200);
        assert_eq!(&w[0..4], b"RIFF");
        assert_eq!(&w[8..12], b"WAVE");
        assert_eq!(&w[12..16], b"fmt ");
        assert_eq!(&w[36..40], b"data");

        let p = parse(&w).unwrap();
        assert_eq!(p.sample_rate, 24000);
        assert_eq!(p.channels, 1);
        assert_eq!(p.data.len(), 200);
    }

    #[test]
    fn 尺寸字段是按规范算的() {
        // ⚠️ 这两个数填错的症状是"播放器/识别端说文件坏了"，而且**看不出是哪儿错**
        let w = from_pcm16(&[0i16; 10], 16000, 1);
        let riff_size = u32::from_le_bytes([w[4], w[5], w[6], w[7]]);
        let data_size = u32::from_le_bytes([w[40], w[41], w[42], w[43]]);
        assert_eq!(riff_size as usize, w.len() - 8, "RIFF 那个数是**文件长度减 8**");
        assert_eq!(data_size, 20, "data 那个数是**PCM 的字节数**");
    }

    #[test]
    fn 立体声的字节率算得对() {
        let w = from_pcm16(&[0i16; 100], 24000, 2);
        let byte_rate = u32::from_le_bytes([w[28], w[29], w[30], w[31]]);
        let block_align = u16::from_le_bytes([w[32], w[33]]);
        assert_eq!(block_align, 4, "2 声道 × 16 位 = 一帧 4 字节");
        assert_eq!(byte_rate, 24000 * 4);
        assert_eq!(parse(&w).unwrap().channels, 2);
    }

    #[test]
    fn 转一圈能还原() {
        let samples: Vec<i16> = (-100..100).collect();
        let w = from_pcm16(&samples, 24000, 1);
        let (back, rate, ch) = pcm16(&w).unwrap();
        assert_eq!(back, samples);
        assert_eq!((rate, ch), (24000, 1));
    }

    #[test]
    fn 采样率声道数都取得到() {
        for (rate, ch) in [(8000u32, 1u16), (16000, 1), (24000, 1), (44100, 2), (48000, 2)] {
            let w = from_pcm16(&[0i16; 8], rate, ch);
            let p = parse(&w).unwrap();
            assert_eq!((p.sample_rate, p.channels), (rate, ch), "填进去的要原样读出来");
        }
    }

    #[test]
    fn 中间夹着别的块也认得() {
        // ⚠️ 真实的 wav 里 `fmt ` 和 `data` 之间**可能夹着 LIST/fact** ——
        //    硬按 44 字节偏移读就会读错（而那是"看起来对、其实错"的那类）
        let mut w = from_pcm16(&[1i16, 2, 3], 24000, 1);
        let mut extra = b"LIST".to_vec();
        extra.extend_from_slice(&6u32.to_le_bytes());
        extra.extend_from_slice(b"INFOxy"); // 6 字节（偶数，不补 pad）
        // 插到 data 之前
        let data_at = 36;
        w.splice(data_at..data_at, extra.iter().copied());
        // 顺带修 RIFF 的长度
        let len = (w.len() - 8) as u32;
        w[4..8].copy_from_slice(&len.to_le_bytes());

        let (back, rate, _) = pcm16(&w).unwrap();
        assert_eq!(back, vec![1, 2, 3], "夹了别的块就读错了");
        assert_eq!(rate, 24000);
    }

    #[test]
    fn 流式wav的占位长度要认得_而且要标记出来() {
        // 🧪 2026-12-06 实测：**TTS 回来的 wav 就是这样的** ——
        //    两个长度字段都写 0x7FFFFFxx（比文件本身还大）
        let mut w = from_pcm16(&[1i16, 2, 3, 4], 24000, 1);
        w[4..8].copy_from_slice(&0x7FFFFFBFu32.to_le_bytes());
        w[40..44].copy_from_slice(&0x7FFFFF9Bu32.to_le_bytes());

        let p = parse(&w).unwrap();
        assert!(p.size_placeholder, "⛔ 占了位要**标记出来**，不许静默");
        let (back, rate, _) = pcm16(&w).unwrap();
        assert_eq!(back, vec![1, 2, 3, 4], "占了位也要把 PCM 取对");
        assert_eq!(rate, 24000);
    }

    #[test]
    fn 只有_data_块宽容_别的块超出去是真坏() {
        // ⛔ 宽容要有边界：`fmt ` 说它有 800 万字节 = 文件真坏了，该报错
        let mut w = from_pcm16(&[0i16; 4], 24000, 1);
        w[16..20].copy_from_slice(&0x007FFFFFu32.to_le_bytes());
        assert!(parse(&w).is_err(), "⛔ fmt 块超出去不该宽容");
    }

    #[test]
    fn 坏输入要报错_不许瞎猜() {
        assert!(parse(b"not a wav at all").is_err());
        assert!(parse(b"RIFF\x00\x00\x00\x00WAVE").is_err(), "没有 data 块");
        // 压缩格式（比如 mp3-in-wav）明确报错，⛔ 不当成 PCM 解
        let mut w = from_pcm16(&[0i16; 4], 24000, 1);
        w[20] = 0x55; // format = 85（MP3）
        assert!(matches!(parse(&w), Err(ref e) if e.contains("只认 PCM")));
    }
}
