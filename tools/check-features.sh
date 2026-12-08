#!/bin/sh
# feature 组合体检：**每一套有意义的组合都要编得过、而且零警告**
#
# ── 为什么要它 ──────────────────────────────────────────────────
#   ⚠️ `cargo test` **默认只测默认 feature**。
#      ⇒ 没测到的组合会**烂**，而且症状是"在 A 组合编得出来、在 B 组合编不过"
#        （某个 `use` 被 feature 挡了 / 某个 helper 变成死代码）。
#   ⛔ 而这种症状**你不会天天去撞** —— 等你撞到的时候，它已经烂了很久了。
#
#   ⭐ 所以把"有意义的组合"列出来逐个编一遍（同上游那条：**判据做成机械检查**）。
#
# ── 三条规矩 ────────────────────────────────────────────────────
#   ① ⛔ **零警告**才算过 —— 有警告就说明"有东西只在一半组合里活着"，
#      而那正是这个脚本要抓的（🧪 它第一次跑就抓到 3 个 HTML helper 站错了层）
#   ② ⚠️ 组合不能像 workspace 成员那样反推 ⇒ **还是列出来的**：
#      加 feature 时要回来加一行（**已知的短板**，别假装它自动）
#   ③ ⛔ **不用管道进 while** —— 那是子 shell，`bad` 加不出去、退出码就废了
#      （🧪 第一版就是这么写的，看着对、其实永远退 0）
#
#   🧪 2026-12-08 又抓到一次：往 `app.rs` 里插了一个方法 + 文档注释，
#      **把上面那个 `#[allow(dead_code)]` 顶到了别的函数头上** ⇒
#      "拿掉 web" 那一半立刻报「method `stats` is never used」。
#      ⭐ 属性 / 文档注释的顺序**会改它挂在谁身上** —— 这条只有**编另一半**才看得见。
#
# 用法：  sh tools/check-features.sh
#         sh tools/check-features.sh -v     # 把每个组合的输出也打出来

set -u
cd "$(dirname "$0")/.." || exit 99
export PATH="$HOME/.cargo/bin:$PATH"

VERBOSE=0
[ "${1:-}" = "-v" ] && VERBOSE=1

OUT=/tmp/agp-feat-$$.txt
bad=0

# ⚠️ 加 feature 时**回来加一行**（见上面规矩②）
check() {
    name="$1"
    shift
    cargo build "$@" >"$OUT" 2>&1
    rc=$?
    warns=$(grep -c '^warning' "$OUT" 2>/dev/null || true)
    warns=${warns:-0}

    if [ "$rc" -ne 0 ]; then
        printf '  ⛔ %-12s 编不过（退出码 %s）\n' "$name" "$rc"
        sed 's/^/      /' "$OUT" | head -12
        bad=$((bad + 1))
    elif [ "$warns" -ne 0 ]; then
        printf '  ⚠️ %-12s 编过了，但有 %s 条警告 —— ⛔ 那说明有东西只在一半组合里活着\n' "$name" "$warns"
        grep '^warning' "$OUT" | sed 's/^/      /' | head -8
        bad=$((bad + 1))
    else
        printf '  ✅ %-12s 编得过 · 零警告\n' "$name"
    fi
    [ "$VERBOSE" = "1" ] && sed 's/^/      /' "$OUT" | tail -5
}

echo "== feature 组合体检 =="
echo "  ── services/agentd：界面是不是可摘的 ──"
check "默认（带网页）" -p agentd
check "只大脑（拿掉网页）" -p agentd --no-default-features

echo
echo "  ── device：场景挑组件（⭐ 一档一档单独开）──"
check "全量（默认）" -p brain-device
check "只有对话 llm" -p brain-device --no-default-features --features llm
check "只有记忆 notes" -p brain-device --no-default-features --features notes
check "只有嗓子 tts" -p brain-device --no-default-features --features tts
check "只有耳朵 asr" -p brain-device --no-default-features --features asr
check "只有会话 session" -p brain-device --no-default-features --features session
check "什么都不开" -p brain-device --no-default-features

echo
if [ "$bad" -eq 0 ]; then
    echo "  结论：✅ 两套都过"
    echo "  ⭐ 而「拿掉网页还编得过、而且零警告」就是那句话的答案："
    echo "     **services/agentd 剩下的那部分（app.rs 的路由 + 组装）是一个"
    echo "       没有界面的 HTTP 大脑** ⇒ 它能被 SuperDuck 拿走。"
    rm -f "$OUT"
    exit 0
fi
echo "  结论：⛔ $bad 套不合格"
rm -f "$OUT"
exit 2
