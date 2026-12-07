//! ⭐⭐ **「它能记住你」的判据**。
//!
//! 这条是整件事的意义所在 —— 前面那些测试都在验零件，这条验的是**那句话真的记住了**：
//!
//! ```text
//! 第一轮：说出来 → 模型调 memory_save → 真的落盘
//! 第二轮：那条记忆**自己**出现在提示词里（不用再问它一遍）
//! 重启：文件还在 → 它还记着
//! ```
//!
//! ⚠️ 全程**不联网、不用密钥**：假大脑按脚本"决定"要记什么，
//!    而笔记本是**真的**（临时文件）。
//!
//! ⚠️ 为什么不用 `App`：它是**二进制** crate 里的东西，集成测试够不着。
//!    直接用 `Brain` + `FileNotebook` 反而更好 —— 验的就该是这两层。

use brain_core::port::{Body, Notebook, Role, Value};
use brain_core::prompt::briefing;
use brain_device::xiaoxiaobai_persona;
use brain_core::Brain;
use brain_device::xiaoxiaobai;
use brain_device::{FakeBody, FakeLlm, FileNotebook};

/// 一个临时路径（用完自己删）。
struct Tmp(std::path::PathBuf);

impl Tmp {
    fn new(tag: &str) -> Self {
        let p = std::env::temp_dir().join(format!(
            "agp-stepmem-{}-{tag}.json",
            std::process::id()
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

/// 组装一轮：提示词按**现在的记忆**拼（这正是每一轮要做的事）。
fn prompt_for(brain: &Brain<FakeLlm, FakeBody, FileNotebook>) -> String {
    let memories = brain.notebook().memories().unwrap();
    briefing(&xiaoxiaobai_persona(), &brain.body().state(), &xiaoxiaobai(), true, &memories).system
}

#[test]
fn 说给它听_它就记下来_下一轮自己带上() {
    let tmp = Tmp::new("remember");
    let nb = FileNotebook::open(&tmp.0).unwrap();
    let body = FakeBody::new();
    let b = briefing(&xiaoxiaobai_persona(), &body.state(), &xiaoxiaobai(), true, &nb.memories().unwrap());

    // 假大脑"决定"要记下来 —— 真笔记本真的会存
    let llm = FakeLlm::calls("memory_save", vec![("text", Value::Str("用户叫小明".to_string()))]);
    let mut brain = Brain::new(llm, body, b.system, b.tools).with_notebook(nb);

    let report = brain.turn("我叫小明").unwrap();
    assert!(report.refused.is_empty(), "不该有被拒的：{:?}", report.refused);
    assert_eq!(brain.notebook().memories().unwrap().len(), 1, "没记下来");

    // ⭐ **下一轮**：提示词要**自己**把那条带上（不用再问它一遍）
    let p2 = prompt_for(&brain);
    assert!(p2.contains("[关于用户的记忆]"), "记忆那一段没出来：\n{p2}");
    assert!(p2.contains("用户叫小明"), "那条记忆没进提示词：\n{p2}");
}

#[test]
fn 重启之后它还记着() {
    // ⭐ 这条才是"记忆"这个词的意义 —— 不然只是个会话内的变量
    let tmp = Tmp::new("persist");
    {
        let nb = FileNotebook::open(&tmp.0).unwrap();
        let body = FakeBody::new();
        let b = briefing(&xiaoxiaobai_persona(), &body.state(), &xiaoxiaobai(), true, &[]);
        let llm = FakeLlm::calls("memory_save", vec![("text", Value::Str("用户喜欢蓝色".to_string()))]);
        let mut brain = Brain::new(llm, body, b.system, b.tools).with_notebook(nb);
        brain.turn("我喜欢蓝色").unwrap();
    }

    // 重新打开（相当于重启）
    let nb2 = FileNotebook::open(&tmp.0).unwrap();
    let memories = nb2.memories().unwrap();
    let p = briefing(&xiaoxiaobai_persona(), &FakeBody::new().state(), &xiaoxiaobai(), true, &memories).system;
    assert!(p.contains("用户喜欢蓝色"), "重启之后忘了：\n{p}");
}

#[test]
fn 问起以前的事_它去查而不是编() {
    let tmp = Tmp::new("recall");
    let mut nb = FileNotebook::open(&tmp.0).unwrap();
    nb.remember("用户养了一只叫豆豆的猫").unwrap();

    let body = FakeBody::new();
    let b = briefing(&xiaoxiaobai_persona(), &body.state(), &xiaoxiaobai(), true, &nb.memories().unwrap());
    // 模型"决定"去查 —— 但它问的是**查得到**的东西
    let llm = FakeLlm::calls("recall", vec![("query", Value::Str("猫".to_string()))]);
    let mut brain = Brain::new(llm, body, b.system, b.tools).with_notebook(nb);

    brain.turn("我那只猫叫什么来着").unwrap();

    // ⭐ 查到的内容**回给了模型**（在对话里能看到）
    let tool_msgs: Vec<&str> = brain
        .messages()
        .iter()
        .filter(|m| matches!(m.role, Role::Tool))
        .map(|m| m.text.as_str())
        .collect();
    assert!(!tool_msgs.is_empty(), "没有工具回话");
    assert!(
        tool_msgs.iter().any(|t| t.contains("豆豆")),
        "查到的东西没回给模型：{tool_msgs:?}"
    );
}

#[test]
fn 查不到就明说查不到_而不是给个空的() {
    let tmp = Tmp::new("nomatch");
    let nb = FileNotebook::open(&tmp.0).unwrap();

    let body = FakeBody::new();
    let b = briefing(&xiaoxiaobai_persona(), &body.state(), &xiaoxiaobai(), true, &[]);
    let llm = FakeLlm::calls("recall", vec![("query", Value::Str("量子纠缠".to_string()))]);
    let mut brain = Brain::new(llm, body, b.system, b.tools).with_notebook(nb);

    brain.turn("量子纠缠是啥").unwrap();

    let tool_msgs: Vec<&str> = brain
        .messages()
        .iter()
        .filter(|m| matches!(m.role, Role::Tool))
        .map(|m| m.text.as_str())
        .collect();
    // ⭐ 这句是回给模型的 —— 说清楚才不至于让它凭印象编一个
    assert!(
        tool_msgs.iter().any(|t| t.contains("没查到")),
        "查不到时应该**明说**：{tool_msgs:?}"
    );
}

#[test]
fn 没配笔记本时_记事要明说没配() {
    // ⛔⛔ 最要紧的一条：不许**假装记下了**
    let llm = FakeLlm::calls("memory_save", vec![("text", Value::Str("用户叫小明".to_string()))]);
    // ⚠️ 工具表要给全（这条验的是"**没配笔记本**时怎么回"，不是"没给工具"）
    let mut brain = Brain::new(llm, FakeBody::new(), "s", xiaoxiaobai().tools);

    let report = brain.turn("我叫小明").unwrap();

    assert_eq!(report.refused.len(), 1, "应该有一条被拒：{:?}", report.refused);
    assert!(report.refused[0].contains("没配笔记本"), "理由要说清：{:?}", report.refused);

    // ⭐ 而且**回给模型**的话里也说了 —— 不然它以为记上了，会接着往下演
    let tool_msgs: Vec<&str> = brain
        .messages()
        .iter()
        .filter(|m| matches!(m.role, Role::Tool))
        .map(|m| m.text.as_str())
        .collect();
    assert!(tool_msgs.iter().any(|t| t.contains("没记下来")), "{tool_msgs:?}");
}

#[test]
fn 记笔记不算动身体() {
    // ⭐ 关掉"允许动身体"之后，记事/查资料该照样能用（它们不动身体）
    let kept: Vec<&str> = xiaoxiaobai().enabled(false).iter().map(|t| t.name).collect();
    assert!(kept.contains(&"memory_save"), "记事工具被裁掉了");
    assert!(kept.contains(&"recall"), "查资料工具被裁掉了");
}
