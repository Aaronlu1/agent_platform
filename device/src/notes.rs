//! 落盘的笔记本 —— 实现 [`brain_core::port::Notebook`]。
//!
//! ## 为什么这一层住在 `device`
//!
//! 因为"**存哪儿**"是外部世界的事（文件、以后也许是 sqlite、再以后也许是板上的某处）。
//! ⭐ `core` 里只有 trait 和 BM25 那套纯算法 —— 换存储不动逻辑。
//!
//! ## ⚠️ 一个文件坏了怎么办（这条是故意的）
//!
//! `load` 读到**解析不了**的文件时：**把它改名挪到一边**（`xxx.bad`），然后从空开始，
//! 而且**大声说出来**。
//!
//! ⛔ 两个都不许做：
//! - ⛔ **不静默覆盖** —— 那会把人攒的记忆直接抹掉，而且**没人会发现**
//! - ⛔ **不直接罢工** —— 一个坏文件不该让大脑起不来
//!
//! ⭐ 挪到一边是唯一"既保住数据又不挡路"的做法。

use std::path::PathBuf;

use brain_core::notes;
use brain_core::port::{Note, NoteSource, Notebook};

use crate::json::{self, Json};

/// 提示词里最多带多少条记忆。
///
/// ⚠️ 有上限是必要的：记忆只增不减，全塞进提示词会把它撑爆。
/// ⭐ 而且**不全带不等于丢了** —— 剩下的照样能被 `recall` 查到。
pub const PROMPT_MEMORIES: usize = 50;

/// 一篇知识库资料最多多少字。
///
/// ⚠️ 有上限是必要的：一次贴进来一本书，检索会变慢，而且它会**挤掉真正相关的东西**。
const MAX_DOC_CHARS: usize = 20_000;

/// 一条记忆。
#[derive(Debug, Clone)]
struct Memory {
    text: String,
    /// 记下来的时刻（秒）。⚠️ 只用来"最近的排在前面"，⛔ 不参与检索打分。
    at: u64,
}

/// 一篇知识库文档。
#[derive(Debug, Clone)]
struct Doc {
    title: String,
    text: String,
}

/// 存文件的笔记本。
pub struct FileNotebook {
    path: PathBuf,
    memories: Vec<Memory>,
    docs: Vec<Doc>,
}

impl FileNotebook {
    /// 打开（不存在就从空开始）。
    pub fn open(path: impl Into<PathBuf>) -> Result<Self, String> {
        let path = path.into();
        let mut me = Self { path, memories: Vec::new(), docs: Vec::new() };
        me.load()?;
        Ok(me)
    }

    fn load(&mut self) -> Result<(), String> {
        let raw = match std::fs::read_to_string(&self.path) {
            Ok(v) => v,
            // ⚠️ 文件不在 = 第一次用，**不是错误**
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
            Err(e) => return Err(format!("读不了 {}：{e}", self.path.display())),
        };
        if raw.trim().is_empty() {
            return Ok(());
        }

        let Ok(v) = json::parse(&raw) else {
            // ⚠️⚠️ 解析不了 ⇒ **挪到一边**，⛔ 不覆盖、⛔ 也不罢工
            let aside = self.path.with_extension("bad");
            let moved = std::fs::rename(&self.path, &aside).is_ok();
            eprintln!(
                "⚠️ 笔记本解析不了（{}）—— {}",
                self.path.display(),
                if moved {
                    format!("已挪到 {}，这次从空的开始。⭐ 数据还在，别删它", aside.display())
                } else {
                    "而且挪不动它 —— ⛔ 下次启动还会撞上同一件事".to_string()
                }
            );
            return Ok(());
        };

        if let Some(items) = v.get("memories").and_then(Json::as_arr) {
            for m in items {
                let text = m.get("text").and_then(Json::as_str).unwrap_or("").trim().to_string();
                if text.is_empty() {
                    continue;
                }
                let at = m.get("at").and_then(Json::as_f64).unwrap_or(0.0) as u64;
                self.memories.push(Memory { text, at });
            }
        }
        if let Some(items) = v.get("knowledge").and_then(Json::as_arr) {
            for d in items {
                let text = d.get("text").and_then(Json::as_str).unwrap_or("").to_string();
                if text.trim().is_empty() {
                    continue;
                }
                let title = d.get("title").and_then(Json::as_str).unwrap_or("").to_string();
                self.docs.push(Doc { title, text });
            }
        }
        Ok(())
    }

    /// 原子写（先写 `.tmp` 再 rename）—— 读者永远看不到半行。
    fn save(&self) -> Result<(), String> {
        let obj = Json::Obj(vec![
            (
                "memories".to_string(),
                Json::Arr(
                    self.memories
                        .iter()
                        .map(|m| {
                            Json::Obj(vec![
                                ("text".to_string(), Json::str(m.text.clone())),
                                ("at".to_string(), Json::Num(m.at as f64)),
                            ])
                        })
                        .collect(),
                ),
            ),
            (
                "knowledge".to_string(),
                Json::Arr(
                    self.docs
                        .iter()
                        .map(|d| {
                            Json::Obj(vec![
                                ("title".to_string(), Json::str(d.title.clone())),
                                ("text".to_string(), Json::str(d.text.clone())),
                            ])
                        })
                        .collect(),
                ),
            ),
        ]);

        if let Some(dir) = self.path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|e| format!("建不了目录 {}：{e}", dir.display()))?;
            }
        }
        let tmp = self.path.with_extension("tmp");
        std::fs::write(&tmp, json::write(&obj)).map_err(|e| format!("写不了 {}：{e}", tmp.display()))?;
        std::fs::rename(&tmp, &self.path).map_err(|e| format!("挪不了 {}：{e}", self.path.display()))
    }

    /// 加一篇知识库文档。
    ///
    /// ⚠️ 一篇文档**也有上限** —— 不然一次贴进来一本书，
    ///    检索会变慢、而且它会挤掉真正相关的东西。
    pub fn add_doc(&mut self, title: &str, text: &str) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("资料内容是空的".to_string());
        }
        if text.chars().count() > MAX_DOC_CHARS {
            return Err(format!(
                "这篇太长了（{} 字，单篇上限 {MAX_DOC_CHARS}）—— 拆开成几篇再喂",
                text.chars().count()
            ));
        }
        self.docs.push(Doc { title: title.trim().to_string(), text: text.to_string() });
        self.save()
    }
}

fn now_s() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

impl Notebook for FileNotebook {
    fn remember(&mut self, text: &str) -> Result<(), String> {
        let text = text.trim();
        if text.is_empty() {
            return Err("空的记不下来".to_string());
        }
        // ⚠️ 一模一样的不重复记 —— 不然模型反复说同一件事会把它刷爆
        if self.memories.iter().any(|m| m.text == text) {
            return Ok(());
        }
        self.memories.push(Memory { text: text.to_string(), at: now_s() });
        self.save()
    }

    fn learn(&mut self, title: &str, text: &str) -> Result<(), String> {
        self.add_doc(title, text)
    }

    fn stats(&self) -> (usize, usize) {
        (self.memories.len(), self.docs.len())
    }

    fn memories(&self) -> Result<Vec<Note>, String> {
        // ⭐ **最近的排前面**（提示词里先看见新鲜的），最多 `PROMPT_MEMORIES` 条
        let mut idx: Vec<usize> = (0..self.memories.len()).collect();
        idx.sort_by(|a, b| self.memories[*b].at.cmp(&self.memories[*a].at).then(b.cmp(a)));
        Ok(idx
            .into_iter()
            .take(PROMPT_MEMORIES)
            .map(|i| Note {
                text: self.memories[i].text.clone(),
                source: NoteSource::Memory,
                score: 0.0,
            })
            .collect())
    }

    fn find(&mut self, query: &str, k: usize) -> Result<Vec<Note>, String> {
        // ⭐ 记忆和知识库**一起检索** —— 对大脑来说"查资料"就是一件事，
        //    分两个工具只会让它挑错那个（见 `core::tools` 里 `recall` 的说明）。
        let mut texts: Vec<String> = Vec::new();
        let mut sources: Vec<NoteSource> = Vec::new();
        for m in &self.memories {
            texts.push(m.text.clone());
            sources.push(NoteSource::Memory);
        }
        for d in &self.docs {
            // ⚠️ 标题也进正文 —— 不然按标题找会一条都命不中
            texts.push(if d.title.is_empty() {
                d.text.clone()
            } else {
                format!("{}\n{}", d.title, d.text)
            });
            sources.push(NoteSource::Knowledge);
        }

        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        Ok(notes::rank(query, &refs, k)
            .into_iter()
            .map(|(i, score)| Note { text: texts[i].clone(), source: sources[i], score })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 一个临时路径（用完自己删）。
    struct Tmp(PathBuf);
    impl Tmp {
        fn new(tag: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "agp-notes-{}-{}-{tag}.json",
                std::process::id(),
                now_s()
            ));
            let _ = std::fs::remove_file(&p);
            Self(p)
        }
    }
    impl Drop for Tmp {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.0);
            let _ = std::fs::remove_file(self.0.with_extension("bad"));
            let _ = std::fs::remove_file(self.0.with_extension("tmp"));
        }
    }

    #[test]
    fn 记一条然后能查回来() {
        let t = Tmp::new("roundtrip");
        let mut n = FileNotebook::open(&t.0).unwrap();

        n.remember("用户最喜欢的颜色是蓝色").unwrap();
        assert_eq!(n.memories().unwrap().len(), 1);

        let hits = n.find("颜色", 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].text.contains("蓝色"));
        assert_eq!(hits[0].source, NoteSource::Memory);
    }

    #[test]
    fn 关掉再打开还在() {
        // ⭐ 这条例据才是"记忆"这个词的意义
        let t = Tmp::new("persist");
        {
            let mut n = FileNotebook::open(&t.0).unwrap();
            n.remember("用户叫小明").unwrap();
        }
        let n2 = FileNotebook::open(&t.0).unwrap();
        assert_eq!(n2.memories().unwrap().len(), 1);
        assert!(n2.memories().unwrap()[0].text.contains("小明"));
    }

    #[test]
    fn 一模一样的不重复记() {
        let t = Tmp::new("dedup");
        let mut n = FileNotebook::open(&t.0).unwrap();
        n.remember("用户叫小明").unwrap();
        n.remember("用户叫小明").unwrap();
        n.remember("  用户叫小明  ").unwrap(); // ⚠️ 前后空白不算不同
        assert_eq!(n.memories().unwrap().len(), 1);
    }

    #[test]
    fn 空的和空白的不许记() {
        let t = Tmp::new("empty");
        let mut n = FileNotebook::open(&t.0).unwrap();
        assert!(n.remember("").is_err());
        assert!(n.remember("   ").is_err());
        assert_eq!(n.memories().unwrap().len(), 0);
    }

    #[test]
    fn 知识库的文档也能查到_而且标着来源() {
        let t = Tmp::new("kb");
        let mut n = FileNotebook::open(&t.0).unwrap();
        n.add_doc("机器人保养", "每三个月给舵机上一点润滑油").unwrap();

        let hits = n.find("润滑油", 5).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].source, NoteSource::Knowledge, "来源要标对");
        // ⚠️ 标题也要能被搜到
        assert_eq!(n.find("保养", 5).unwrap().len(), 1);
    }

    #[test]
    fn 记忆和知识库一起查() {
        let t = Tmp::new("both");
        let mut n = FileNotebook::open(&t.0).unwrap();
        n.remember("用户喜欢蓝色").unwrap();
        n.add_doc("配色", "蓝色是一种冷色调").unwrap();

        let hits = n.find("蓝色", 5).unwrap();
        assert_eq!(hits.len(), 2, "两边都该被查到");
        assert!(hits.iter().any(|h| h.source == NoteSource::Memory));
        assert!(hits.iter().any(|h| h.source == NoteSource::Knowledge));
    }

    #[test]
    fn 坏文件被挪到一边_而不是被覆盖() {
        // ⛔⛔ 这条最重要：静默覆盖会把人攒的记忆直接抹掉，而且没人会发现
        let t = Tmp::new("corrupt");
        std::fs::write(&t.0, "{这不是合法 JSON").unwrap();

        let mut n = FileNotebook::open(&t.0).unwrap(); // ⚠️ 不许罢工
        assert_eq!(n.memories().unwrap().len(), 0);

        // ⭐ 数据还在（挪到 .bad 了）
        let aside = t.0.with_extension("bad");
        assert!(aside.exists(), "⛔ 坏文件被抹了 —— 数据没了");
        assert!(std::fs::read_to_string(&aside).unwrap().contains("这不是合法 JSON"));

        // 而且新的还能正常用
        n.remember("新的一条").unwrap();
        assert_eq!(n.memories().unwrap().len(), 1);
    }

    #[test]
    fn 文件不在不是错误() {
        let t = Tmp::new("missing");
        let n = FileNotebook::open(&t.0).unwrap();
        assert_eq!(n.stats(), (0, 0));
    }

    #[test]
    fn 太长的资料要拒() {
        let t = Tmp::new("toolong");
        let mut n = FileNotebook::open(&t.0).unwrap();
        let long = "字".repeat(MAX_DOC_CHARS + 1);
        let err = n.learn("太长", &long).unwrap_err();
        assert!(err.contains("太长"), "理由要说清：{err}");
        assert_eq!(n.stats().1, 0, "被拒的不该进库");
    }

    #[test]
    fn 教一篇资料_条数跟着涨() {
        let t = Tmp::new("learn");
        let mut n = FileNotebook::open(&t.0).unwrap();
        assert_eq!(n.stats(), (0, 0));
        n.remember("用户叫小明").unwrap();
        n.learn("保养手册", "每三个月上油").unwrap();
        assert_eq!(n.stats(), (1, 1), "记忆和资料要分开数");
    }

    #[test]
    fn 查不到就返回空的() {
        let t = Tmp::new("nomatch");
        let mut n = FileNotebook::open(&t.0).unwrap();
        n.remember("用户喜欢蓝色").unwrap();
        assert!(n.find("量子纠缠", 5).unwrap().is_empty());
    }

    #[test]
    fn 记忆太多时只带最近的那一批() {
        let t = Tmp::new("cap");
        let mut n = FileNotebook::open(&t.0).unwrap();
        for i in 0..(PROMPT_MEMORIES + 10) {
            n.remember(&format!("第 {i} 条")).unwrap();
        }
        assert_eq!(n.memories().unwrap().len(), PROMPT_MEMORIES, "提示词那批要有上限");
        // ⭐ 但**存储不限** —— 剩下的还能查到
        assert_eq!(n.stats().0, PROMPT_MEMORIES + 10);
        assert!(!n.find("第 3 条", 5).unwrap().is_empty(), "旧的也该查得到");
    }
}
