#!/bin/sh
# ⭐⭐ **真机 e2e 的一个入口** —— 把三条"要联网、要花钱"的判据串起来跑。
#
# ## ⛔ 为什么它**不在 `make check` 里**
#
# 这三条都要：① **大脑起着**（`make serve LIVE=1`）② **密钥在环境里** ③ **联网 + 花钱**。
# ⭐ 而 `make check` 那条铁律是"**不联网、不花钱也能验**"（那是它的命门，⛔ 不能松）。
# ⇒ 所以它们住这儿，**由人来按**（同 `make live` / `make measure` 那两条）。
#
# ## 它跑哪三条（⭐ 每条都是一条**真机判据**）
#
# | WHAT | 验什么 | 出处 |
# |---|---|---|
# | `talk` | `POST /talk`（realtime · **一次一轮**）：TTS 念一句已知的话 → 灌进去 → 它听对了、回了话、回的是真 wav | 甲·第三步 |
# | `rtalk` | **持续那一组**（`/talk/open`→`/feed`→`/events`→`/close`）：**一条会话连着两轮** | 第二条语音路 |
# | `stream` | ⭐ **流式的节奏**（边喂边收 · `wait_ms=0`）+ ⭐ **插话打断**（A 独答 vs 被掐剩多少） | 7.6 |
#
# ## 用法
#
# ```sh
# set -a; . ~/.config/agent_platform/key.env; set +a    # 密钥先进环境（⛔ 别贴进命令行）
# make serve LIVE=1                                      # 另开一个窗口起着
# make e2e                                               # 三条都跑
# make e2e WHAT=stream                                   # 只跑一条
# ```
#
# ## 判据
#
# 每条脚本**自己印它挂在哪条判据上**（含它当时说的原话）；**有任何一条挂了 ⇒ 退出 2** ⇒ 能当 CI 判据。
# ⚠️ 前置缺了（没密钥 / 大脑没起）⇒ 退出 **3** —— ⭐ 那是"**环境没配**"，⛔ 不是"这条路坏了"，
#    两种错**形状不一样**（同 `cmemory/02` 那条：401 是 key 不对、403 是没额度）。

set -u
WHAT="${1:-all}"
PORT="${PORT:-8090}"
HERE=$(dirname "$0")

say() { printf '%s\n' "$*"; }

# ── 前置检查：⚠️ 缺一样就**明说**，⛔ 别让它变成"脚本自己挂了" ──
if [ -z "${DASHSCOPE_API_KEY:-}" ]; then
    say "⛔ 环境里没有 DASHSCOPE_API_KEY —— 先跑：set -a; . ~/.config/agent_platform/key.env; set +a"
    exit 3
fi
if ! curl -sf --max-time 2 "http://127.0.0.1:$PORT/health" >/dev/null 2>&1; then
    say "⛔ $PORT 上没有大脑 —— 另开一个窗口先起：make serve LIVE=1"
    exit 3
fi
say "⭐ 前置都在（密钥在环境里 · 大脑在 $PORT 上）"
say ""

run_one() {
    name="$1"
    file="$2"
    say "════════ $name ════════"
    PORT="$PORT" python3 "$HERE/e2e/$file"
    code=$?
    say "   ⇒ $name 退出码：$code"
    say ""
    return $code
}

case "$WHAT" in
    all | talk | rtalk | stream) ;;
    *)
        say "⛔ 不认识的 WHAT=$WHAT（只有 talk / rtalk / stream / all）"
        exit 2
        ;;
esac

fails=0
if [ "$WHAT" = "all" ] || [ "$WHAT" = "talk" ]; then
    run_one "talk（一次一轮那条：/talk）" talk.py || fails=$((fails + 1))
fi
if [ "$WHAT" = "all" ] || [ "$WHAT" = "rtalk" ]; then
    run_one "rtalk（持续那一组：一条会话连着两轮）" rtalk.py || fails=$((fails + 1))
fi
if [ "$WHAT" = "all" ] || [ "$WHAT" = "stream" ]; then
    run_one "stream（流式的节奏 + 插话打断）" stream.py || fails=$((fails + 1))
fi

if [ "$fails" = "0" ]; then
    say "✅ e2e 全过（$WHAT）"
    exit 0
fi
say "⛔ 挂了 $fails 条（$WHAT）—— ⚠️ 每条自己已经把「挂在哪条判据上」印出来了"
exit 2
