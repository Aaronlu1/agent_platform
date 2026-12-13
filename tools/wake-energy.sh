#!/bin/sh
# ⭐⭐ **M2 的第一个"信号源"：能量门**（宿主实现）—— ⚠️ 宿主侧胶水（⛔ 不是平台的一部分）。
#
# ## 它是什么
#
# `wake.sh` 那个门**只管"该不该醒"**，而"谁告诉它"是**一格可替换的东西**（`WAKE_SRC`）。
# 这个脚本就是那一格的一个**实现**：**听**——听到"比背景响得多"的动静就**退出 0**（= 醒了）。
#
# ```sh
# WAKE_SRC="cmd:sh tools/wake-energy.sh" make wake      # ⭐ 只换信号源那一格
# ```
#
# ## ⚠️⚠️ 一个必须说清的矛盾（不然就是自欺）
#
# 能量门**必然要一直占着麦克风**（它就是"听着"）—— 而这**正好违反** [01 · 二·五] 第一条
# 「⛔ 不许常开」。⭐ 所以：
# - **宿主上**：这个门只是**量判据 + 定形状**的载体（⛔ 它**不省电**，别拿它当成果）
# - **板上**：⛔ **不要这么做** —— 那里 `audiod` **本来就一直开着** arecord 跑电平表
#   ⇒ ⭐ 那时"听"是**免费的**，信号源换成"**读它**"（谁持有设备谁干活），⛔ 不是再开一个麦
#
# ⇒ 一句话：**这个脚本测的是"门这一格能不能被替换"，⛔ 不是"宿主上省了多少电"。**
#
# ## 判据（⭐ 在 `make wake-idle` 里，离线可跑）
#
# 放一段**音乐/环境噪声** ⇒ ⛔ 一次都不该开门 · TTS 念一句**已知的话** ⇒ 该开
# （⭐ 那两个率 —— 假阳/小时 与 假阴 —— 就是"体验 vs 功耗"的平衡点，M2 要真跑量出来。）
#
# ## 可调的旋钮（⚠️ 都是环境变量，⛔ 别写死在代码里）
#
# | 变量 | 默认 | 意思 |
# |---|---|---|
# | `WIN` | `0.25` | 每窗录多少秒（⚠️ 越短越灵、也越费） |
# | `GAIN` | `3.0` | 比"噪声底"高几倍算**有人说话** |
# | `FLOOR_WIN` | `8` | 噪声底用最近几窗的**最小值**估（⚠️ 会跟着环境慢慢漂） |
# | `RAW` | `/tmp/agp-wake-win.raw` | 每窗落哪儿（⚠️ 每次覆盖） |
#
# ⚠️ 退出码：**0 = 醒了**（有动静）· `1` = 这次没听到（正常）· **2 = 环境坏了**（麦克风起不来）。

set -u

WIN="${WIN:-0.25}"
GAIN="${GAIN:-3.0}"
FLOOR_WIN="${FLOOR_WIN:-8}"
RAW="${RAW:-/tmp/agp-wake-win.raw}"

# ⚠️ 噪声底那一摞（用"最近几窗的最小值"估 —— 简单、够用，⛔ 不做花活）
FLOOR_FILE="${FLOOR_FILE:-/tmp/agp-wake-floor.txt}"
: >"$FLOOR_FILE"
n=0

while :; do
    # ── 录一小窗（⭐ 阻塞地等它录满；⛔ 不是"轮询一次问一下"）──
    if ! timeout "$WIN" parecord --format=s16le --rate=16000 --channels=1 "$RAW" 2>/dev/null; then
        echo "⛔ 麦克风起不来（WSLg 的 RDPSource 那条通吗？先 make rec S=1 试一下）" >&2
        exit 2
    fi

    # ── 这一窗的响度（RMS）──
    rms=$(python3 -I -c 'import math,struct,sys
b=open(sys.argv[1],"rb").read()
n=len(b)//2
if n==0:
    print(0); raise SystemExit
s=struct.unpack("<%dh"%n, b[:n*2])
print(int(math.sqrt(sum(x*x for x in s)/n)))' "$RAW" 2>/dev/null || echo 0)

    # ── 噪声底 = 最近 FLOOR_WIN 窗里最小的那个（⚠️ 只收"很轻"的那些，免得把人声当底）──
    printf '%s\n' "$rms" >>"$FLOOR_FILE"
    n=$((n + 1))
    if [ "$n" -gt "$FLOOR_WIN" ]; then
        tail -n "$FLOOR_WIN" "$FLOOR_FILE" >"$FLOOR_FILE.t" && mv "$FLOOR_FILE.t" "$FLOOR_FILE"
    fi
    floor=$(sort -n "$FLOOR_FILE" | head -1)

    hit=$(python3 -I -c 'import sys
r,f,g=float(sys.argv[1]),float(sys.argv[2]),float(sys.argv[3])
print(1 if r > max(f*g, 200) else 0)' "$rms" "$floor" "$GAIN")

    if [ "$hit" = "1" ]; then
        echo "🔔 听到动静了（这一窗 rms=$rms · 噪声底=$floor · 门槛 $GAIN 倍）"
        exit 0
    fi
    echo "…（静：rms=$rms · 噪声底=$floor）"
done
