//! 笔记的**检索** —— 纯逻辑，住 `core`（⛔ 零依赖、⛔ 不碰文件）。
//!
//! ## ⚠️ 为什么是 BM25 而不是 embedding
//!
//! | | BM25 | embedding + 向量检索 |
//! |---|---|---|
//! | 算力 | ⭐ 纯字符串计数 | 要模型（板上 NPU 只够小 CNN） |
//! | 依赖 | ⭐ 无 | 一个 embedding 服务 / 本地模型 |
//! | 几百条这个规模 | ⭐ 够用 | 杀鸡用牛刀 |
//!
//! ⭐ 同小小白那套的判断。**真不够用了再换** —— 那时数据也说明得了话。
//!
//! ## ⭐ 中文没有空格 ⇒ 按【二元字】切
//!
//! `"往前走"` → `往前` / `前走`。这是这个规模下的标准做法：
//! 不用装分词器，而且**召回**比单字好得多（单字太容易撞）。
//! ASCII 还是按**单词**切（`robot_walk` 这种标识符得整个留着）。
//!
//! ## ⛔ 这一层不做的事
//!
//! 不落盘（那是 `device`）· 不管注入提示词（那是 `prompt`）· 不认识"记忆"和"知识库"的区别
//! （那是调用方的事 —— 这里只管"给你一篇文本，问它像不像"）。

/// BM25 的两个调节旋钮（和常见取值一致）。
const K1: f64 = 1.4;
const B: f64 = 0.75;

/// ⭐ 切词：**ASCII 按单词、中文按二元字**。
///
/// ⚠️ 两边都留着：`qwen3-tts-flash` 要被当成一个词，
///    而 `"你好世界"` 要切成 `你好`/好世/世界`。
pub fn tokenize(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut word = String::new();
    let mut cjk = String::new();

    // ⚠️ 一个字符一个字符地分类累积 —— ⛔ 不要用正则（那要引库）
    let flush_word = |w: &mut String, out: &mut Vec<String>| {
        if !w.is_empty() {
            out.push(w.to_lowercase());
            w.clear();
        }
    };
    // ⚠️ 中文串 → **二元组 + 单字都收**。
    //
    // 🧪 2026-12-06 栽过：一开始**只收二元组**，于是查「猫」命不中
    //    「用户养了一只叫豆豆**的猫**」—— 因为那个串里只有 `的猫`，没有 `猫`。
    //    ⚠️ 这是**真的漏召回**，而且症状很贼：**查常用词没事，查短词就空手而归**。
    //
    // ⭐ 单字会不会太吵？不会 —— 常用字（的/了/是）在哪篇都有，IDF 自然把它们压下去；
    //    而`猫`这种少见的字，权重反而高。BM25 的 IDF 本来就是干这个的。
    let flush_cjk = |s: &mut String, out: &mut Vec<String>| {
        let chars: Vec<char> = s.chars().collect();
        for pair in chars.windows(2) {
            out.push(pair.iter().collect());
        }
        for c in &chars {
            out.push(c.to_string());
        }
        s.clear();
    };

    for c in text.chars() {
        if is_cjk(c) {
            flush_word(&mut word, &mut out);
            cjk.push(c);
        } else if c.is_alphanumeric() || c == '_' || c == '-' {
            flush_cjk(&mut cjk, &mut out);
            word.push(c);
        } else {
            flush_word(&mut word, &mut out);
            flush_cjk(&mut cjk, &mut out);
        }
    }
    flush_word(&mut word, &mut out);
    flush_cjk(&mut cjk, &mut out);
    out
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32, 0x3400..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF)
}

/// 按 BM25 给几篇文本打分，返回 `(下标, 分数)`，**降序**、只留分 > 0 的。
///
/// ⚠️ `k` 是"最多要几条"；返回的可能比它少（查询的词一条都没命中）。
pub fn rank(query: &str, docs: &[&str], k: usize) -> Vec<(usize, f64)> {
    let terms: Vec<String> = {
        let mut t = tokenize(query);
        t.sort();
        t.dedup();
        t
    };
    if terms.is_empty() || docs.is_empty() {
        return Vec::new();
    }

    // 每篇文档的词频 + 长度
    let mut counts: Vec<std::collections::HashMap<String, u32>> = Vec::with_capacity(docs.len());
    let mut lens: Vec<usize> = Vec::with_capacity(docs.len());
    for d in docs {
        let toks = tokenize(d);
        lens.push(toks.len().max(1));
        let mut m = std::collections::HashMap::new();
        for t in toks {
            *m.entry(t).or_insert(0) += 1;
        }
        counts.push(m);
    }
    let avg = lens.iter().sum::<usize>() as f64 / lens.len() as f64;
    let n = docs.len() as f64;

    let mut scored: Vec<(usize, f64)> = Vec::new();
    for (i, c) in counts.iter().enumerate() {
        let mut score = 0.0;
        for term in &terms {
            let tf = match c.get(term) {
                Some(v) => *v as f64,
                None => continue,
            };
            // 有几篇文档含这个词
            let df = counts.iter().filter(|c| c.contains_key(term)).count() as f64;
            let idf = (1.0 + (n - df + 0.5) / (df + 0.5)).ln();
            let denom = tf + K1 * (1.0 - B + B * lens[i] as f64 / avg);
            score += idf * tf * (K1 + 1.0) / denom;
        }
        if score > 0.0 {
            scored.push((i, score));
        }
    }

    // ⚠️ 分数降序；**同分按下标升序** —— 否则同样的输入会给出不同的顺序，
    //    判据就跟着飘了（可复现是硬要求）。
    scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal).then(a.0.cmp(&b.0)));
    scored.truncate(k);
    scored
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn 中文二元组和单字都收() {
        // ⭐ **单字必须收** —— 不然查「猫」命不中「…的猫」（🧪 栽过，见 tokenize 的注释）
        assert_eq!(tokenize("往前走"), vec!["往前", "前走", "往", "前", "走"]);
        assert_eq!(tokenize("走"), vec!["走"]);
    }

    #[test]
    fn 短词也查得到() {
        // ⭐ 这条就是那个 bug 的判据
        let docs = ["用户养了一只叫豆豆的猫"];
        assert_eq!(rank("猫", &docs, 5).len(), 1, "⛔ 单字查询漏召回了");
        assert_eq!(rank("豆豆", &docs, 5).len(), 1);
    }

    #[test]
    fn ascii_按单词切而且不分大小写() {
        assert_eq!(tokenize("Robot_Walk"), vec!["robot_walk"]);
        assert_eq!(tokenize("qwen3-tts-flash"), vec!["qwen3-tts-flash"]);
        // 中英混排：两边都要出来
        let t = tokenize("它是 qwen 模型");
        assert!(t.contains(&"qwen".to_string()));
        assert!(t.contains(&"模型".to_string()));
    }

    #[test]
    fn 标点断开_不造跨词的假二元组() {
        // ⭐ 这条是**跑出来才发现的**（原来我以为标点不断）：
        //    `"你好，世界！"` → `["你好", "世界"]` —— 标点**断开**了中文串，
        //    所以不会造出 `"好世"` 那种**跨词**的假二元组。
        //    ⚠️ 这是**对的**：`"好世"` 根本不是个词，留着它只会带来噪声命中。
        assert_eq!(tokenize("你好，世界！"), vec!["你好", "你", "好", "世界", "世", "界"]);
        // ⚠️ 而且**不许产生空词**（分词器里最容易漏的一种脏数据）
        assert!(tokenize("你好，，，世界").iter().all(|t| !t.is_empty()));
        assert!(tokenize("   ").is_empty());
        assert!(tokenize("!!!").is_empty());
    }

    #[test]
    fn 命中的排在前面() {
        let docs = ["我最喜欢的颜色是蓝色", "今天天气不错", "他住在北京"];
        let hits = rank("颜色", &docs, 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0, 0, "命中的那篇应该排第一");
    }

    #[test]
    fn 一条都没命中就返回空的() {
        let docs = ["今天天气不错"];
        assert!(rank("量子力学", &docs, 5).is_empty());
        // ⚠️ 空查询也不该乱给东西
        assert!(rank("", &docs, 5).is_empty());
        assert!(rank("天气", &[], 5).is_empty());
    }

    #[test]
    fn 最多只给_k_条() {
        let docs = ["天气 天气 天气", "天气", "天气 好"];
        assert_eq!(rank("天气", &docs, 2).len(), 2);
    }

    #[test]
    fn 同样的输入给同样的顺序() {
        // ⭐ 可复现是硬要求 —— 同分不能靠运气排（HashMap 的遍历顺序是会变的）
        let docs = ["天气", "天气", "天气"];
        let a: Vec<usize> = rank("天气", &docs, 5).iter().map(|(i, _)| *i).collect();
        for _ in 0..20 {
            let b: Vec<usize> = rank("天气", &docs, 5).iter().map(|(i, _)| *i).collect();
            assert_eq!(a, b, "⛔ 顺序飘了 —— 同分要按下标排");
        }
        assert_eq!(a, vec![0, 1, 2]);
    }

    #[test]
    fn 短文档比长文档占优() {
        // BM25 的 b 参数就是干这个的：长文档里出现同一个词，不该比短文档更值钱
        let docs = ["颜色", "颜色 加上 一大堆 和 主题 无关 的 词 在 这里 凑 长度"];
        let hits = rank("颜色", &docs, 5);
        assert_eq!(hits[0].0, 0);
    }

    #[test]
    fn 分数是正的而且是降序() {
        let docs = ["猫 猫 猫", "猫", "狗"];
        let hits = rank("猫", &docs, 5);
        assert!(hits.iter().all(|(_, s)| *s > 0.0));
        for w in hits.windows(2) {
            assert!(w[0].1 >= w[1].1, "⛔ 不是降序：{hits:?}");
        }
        assert_eq!(hits.len(), 2, "「狗」那篇不该进来");
    }
}
