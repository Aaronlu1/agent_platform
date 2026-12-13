#!/bin/sh
# ⭐⭐ **按需唤醒的那道"门"** —— 宿主侧胶水（⛔ **不是平台的一部分**，同理见 `audio.sh` 的头部）。
#
# ## 它在整条链里占哪一格
#
# ```text
#   待机（⛔ 什么都不开）──[⭐ 唤醒信号]──→ 【门】──开──→ 那条回路（大脑 / realtime 会话）
# ```
#
# ⭐ 它**只管一件事**：决定"**该不该醒**"—— ⛔ 它不认字、不推理，也⛔ 不替大脑说话。
#
# ## ⭐⭐ 要紧的是：**"信号源"这一格不许写死**
#
# | 在哪 | 信号源是谁 | 怎么给 |
# |---|---|---|
# | **宿主（现在）** | ⭐ **人的手指** | 敲一下回车（`WAKE_SRC=enter`，默认） |
# | 任意 | 一条**命令** | `WAKE_SRC="cmd:<命令>"` —— 退出码 0 = 醒了 |
# | ⭐ **板子上（以后）** | **读 `audiod` 的电平表 / 请求-状态文件** | ⭐ 同上，**只换那条命令** —— ⚠️ **形状不变** |
#
# ⚠️ **板上为什么只能"读"**：设备是**独占**的 —— `audiod` 一直开着 `arecord` 跑电平表，
#    第二个进程再 open 麦克风就失败 ⇒ ⭐ **谁持有设备谁干活**（上游那条理由用过第四遍了）。
#    ⇒ ⭐ 上板时换的是**信号来源**，⛔ 不是这个脚本的形状。**而板上"常听"是免费的**（它已经在听了）。
#
# ## ⚠️ 三条"待机时不许开"（判据在 `tools/check-wake-idle.sh` —— ⭐ 离线可验、⛔ 不用麦克风也不花钱）
#
# | # | 不许 | 怎么量（⭐ 由**别人**量，⛔ 不看我自己的账本） |
# |---|---|---|
# | ① | ⛔ 不开麦克风 | 待机时 `pgrep -x parecord` 该是空的 |
# | ② | ⛔ 不发请求 | 待机时一个**桩服务器**上的请求计数该是 **0** |
# | ③ | ⛔ 不空转 | 待机时这个进程的 **CPU 时间 ≈ 0**（阻塞地等，⛔ 不是轮询） |
#
# ## 用法
#
# ```sh
# set -a; . ~/.config/agent_platform/key.env; set +a
# make serve LIVE=1                 # 另开一个窗口起着
# make wake                         # 待机 → 敲回车 → 说一句 → 听到回答（走大脑那条）
# make wake OPEN=rtalk S=5          # 开完门走 realtime 那条（一条会话连着聊两轮）
# ```
#
# ⚠️ **两个"可替换的缝"**（⭐ 就是为了让它能**脱机验**、也为了上板时只换一格）：
#    `WAKE_SRC`（信号源）· `OPEN_CMD`（开门之后干什么）
#    默认的 `OPEN_CMD` 就是**已经验过的**那两条：`audio.sh talk` / `audio.sh rtalk`。

set -u

HERE=$(cd "$(dirname "$0")" && pwd)
ROOT=$(cd "$HERE/.." && pwd)
STATE="${STATE:-$ROOT/cache/wake/state.txt}"
PORT="${PORT:-8090}"
SECS="${S:-3}"
OPEN="${OPEN:-brain}" # brain = 走大脑那条（/listen → /say）· rtalk = 走那条 realtime 会话
WAKE_SRC="${WAKE_SRC:-enter}"

# ⭐ 开门之后干什么 —— ⚠️ 这是**缝**：脱机验的时候整条换掉（指到一个桩服务器上）
if [ -n "${OPEN_CMD:-}" ]; then
    :
elif [ "$OPEN" = "rtalk" ]; then
    OPEN_CMD="sh $HERE/audio.sh rtalk $SECS 2"
else
    OPEN_CMD="sh $HERE/audio.sh talk $SECS"
fi

mkdir -p "$(dirname "$STATE")"
wakes=0

# ⭐ 状态写成一个**一行 key=value** 的文件 —— ⚠️ 形状照着上游 `/run/xxx/*.txt` 那套
#    （⭐ 好处：别人（和人）**只读这个文件**就知道门在干嘛，⛔ 不用猜进程在做什么）
write_state() {
    {
        echo "state=$1"
        echo "wakes=$wakes"
        echo "last_wake=$2"
        echo "wake_src=$WAKE_SRC"
        echo "open=$OPEN"
        echo "port=$PORT"
        echo "pid=$$"
    } >"$STATE"
}

# ⭐ **信号源**（⛔ 不写死"按键"）：退出码 0 = 醒了
wait_for_wake() {
    case "$WAKE_SRC" in
        enter) read -r _ || exit 0 ;;
        cmd:*) sh -c "${WAKE_SRC#cmd:}" ;;
        *)
            echo "⛔ 不认识的 WAKE_SRC=$WAKE_SRC（只有 enter 或 cmd:<命令>）"
            exit 2
            ;;
    esac
}

echo "⭐⭐ 门起来了 —— **待机中**（⛔ 没开麦克风 · ⛔ 没发请求 · ⛔ 没空转）"
echo "   信号源：$WAKE_SRC（⭐ 宿主上就是你的手指：敲回车）"
echo "   醒来之后：$OPEN_CMD"
echo "   服务端：$PORT · 状态文件：$STATE · ⚠️ Ctrl-C 收工"
echo

while :; do
    write_state waiting "-"
    wait_for_wake
    wakes=$((wakes + 1))
    now=$(date "+%H:%M:%S")
    write_state awake "$now"
    echo "🔔 醒了（第 $wakes 次 · $now）—— 开那条回路"

    # ⭐⭐ **敲门之后、录音之前，先探一下服务端活着吗** —— 🧪 2026-12-13 用户的教训：
    #    服务端没起时，他**把话说完**才等到一句 ⛔（5 秒白说）。⭐ 那样很讨厌。
    # ⚠️ 这一步**不破**"待机时一条请求都不发"那条判据 —— 它是**醒了之后**才发的（判据②说的是待机）。
    if ! curl -sf --max-time 2 "http://127.0.0.1:$PORT/health" >/dev/null 2>&1; then
        echo "   ⛔ 服务端（$PORT）**没起** —— 另开一个窗口：make serve LIVE=1"
        echo "      ⚠️ 这一轮**不录了**（你说了它也没处送）—— 回待机"
        write_state waiting "-"
        echo
        continue
    fi
    PORT="$PORT" sh -c "$OPEN_CMD"
    echo "   ⭐ 这一轮完了 —— 回待机（⛔ 什么都没留着）"
    echo
done
