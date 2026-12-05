# device/ —— ② 设备层（core 那两个接口的**实现**）

> 对齐 `radxa_platform/device/`：那一层实现 `RobotIo`，这一层实现 `Llm` 和 `Body`。

## 现在有什么

| 文件 | 是什么 | 状态 |
|---|---|---|
| `src/fake.rs` | **FakeLlm（假大脑）+ FakeBody（假躯体）** | ✅ 有 |
| `src/llm_http.rs` | 真 LLM 客户端（OpenAI 兼容 · 流式） | ⬜ 下一步 |
| `src/body_cmd.rs` | 真躯体：接小脑的控制面 | ⬜ 等 `radxa_platform` 的动作层 |

## ⭐ 为什么"假实现"要住在**设备层**、不住 core

和 `radxa_platform` 把假躯体放在 `device/fake.rs` 是同一个理由：

> **假实现也是"实现"。** core 里只有 `trait`，⛔ 一个具体实现都不该有 ——
> 一旦 core 里出现 FakeXxx，就说明 core 开始知道自己被谁用了。

⭐ 它换来的是本工程的**地基判据**：

> **不联网、不用密钥、不上板** —— 整条「说话 → 工具 → 意图」链路能在宿主机上 `cargo test`。

## ⚠️ 加一个实现的规矩

1. 先看 `core/src/port.rs` 里那个 trait **够不够用**
2. 不够就**先改 trait**（那是 core 的事，要一起想清楚）
3. ⛔ **不要为了省事在实现里绕开 trait** —— 那样逻辑就绑死在实现上了

## ⛔ 这里会出现的、core 里⛔不许出现的东西

JSON · HTTP · TLS · API Key · 串口 · WebSocket。
—— 它们全是"外部世界的事实"，属于**实现**。
