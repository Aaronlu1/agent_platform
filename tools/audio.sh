#!/bin/sh
# ⭐ **宿主侧的音频胶水** —— 让"说一句 → 听到它回答"这条回路在**宿主机上**跑通。
#
# ## ⚠️ 这不是平台的一部分（说清楚）
#
# 平台的逻辑住 `core/`；**硬件那点事**住 `device/` 和将来的 `board/`（README 里那句
# "麦克风 / 喇叭的胶水"）。这个脚本只是在**宿主机**上凑出那两件：
#   · 麦克风 → WSLg 的 `RDPSource`（直连 Windows 的麦克风）→ 裸 PCM
#   · 放音   → 交给 **Windows** 的 PowerShell `Media.SoundPlayer`（⛔ 不走浏览器）
#
# ⭐ 为什么走这条路（2026-12-08 实测）：
#   · WSL 自己**没有**音频栈（aplay/paplay/sox 一个都没装），但 **WSLg 的 Pulse 在**
#     （`/mnt/wslg/PulseServer`，源里有 `RDPSource`）⇒ 录音能录
#   · 放音**不用装 Linux 那套**：从 WSL 叫 Windows 的 PowerShell 播 wav 就行（interop 通），
#     而且我们的 TTS 吐的**正好是 PCM WAV** ⇒ `SoundPlayer` 原生认
#
# ⚠️ 所以这台机器上**不需要** `aplay`/`paplay`。⭐ 而将来上板时，这两件换成板子的麦克风/喇叭
#    —— 形状不变（麦克风进、wav 出）⇒ 这个脚本可以整段丢掉。
#
# 用法：
#   sh tools/audio.sh say "你好呀"       # 让它念一句（要大脑起着 + 有嗓子）
#   sh tools/audio.sh rec 3              # 录 3 秒，再放回来（⭐ 验麦克风）
#   sh tools/audio.sh talk [秒]          # ⭐ 说一句 → 听到它的回答（整条回路）
#
# ⚠️ 要大脑起着（`make serve LIVE=1`），端口跟着 `PORT` 走（默认 8090）。

set -u

PORT="${PORT:-8090}"
# ⚠️ Windows 那边的临时目录（PowerShell 得看得见那个文件 ⇒ ⛔ 不能放 WSL 自己的 /tmp）
WIN_TMP="/mnt/c/Users/${USER:-k}/AppData/Local/Temp"
PS="/mnt/c/Windows/System32/WindowsPowerShell/v1.0/powershell.exe"
WAV="$WIN_TMP/agp-audio.wav"

# `/mnt/c/Users/k/…` → `C:\Users\k\…`（PowerShell 只认 Windows 路径）
win_path() {
    printf '%s' "$1" | sed 's|^/mnt/\([a-z]\)/|\U\1:/|' | tr '/' '\\'
}

play() {
    [ -s "$WAV" ] || { echo "⛔ 没有音频可放（$WAV 是空的）"; return 2; }
    "$PS" -NoProfile -Command \
        "\$p = New-Object Media.SoundPlayer '$(win_path "$WAV")'; \$p.Load(); \$p.PlaySync()" >/dev/null 2>&1
    echo "🔊 放完了（$(wc -c < "$WAV") 字节）"
}

# 裸 PCM（16 kHz 单声道 s16le）套个 44 字节的头 → wav。
# ⚠️ 套头这一步**必须是**这一步：ASR 要 wav，而 `/say` 回来的本来就是 wav
#    （所以这里只需要"录进来的裸 PCM"这一处套头）
wrap_pcm() {
    python3 - "$1" "$2" "$3" <<'PY'
import sys, wave
raw, out, rate = sys.argv[1], sys.argv[2], int(sys.argv[3])
data = open(raw, "rb").read()
w = wave.open(out, "wb")
w.setnchannels(1); w.setsampwidth(2); w.setframerate(rate)
w.writeframes(data); w.close()
print("套头完成：%d 字节 PCM → %d 字节 wav" % (len(data), len(data) + 44))
PY
}

say() {
    t="$1"
    enc=$(python3 -c 'import sys,urllib.parse;print(urllib.parse.quote(sys.argv[1]))' "$t")
    code=$(curl -s --max-time 60 -o "$WAV" -w '%{http_code}' "http://127.0.0.1:$PORT/say?t=$enc")
    [ "$code" = "200" ] || { echo "⛔ /say 回了 $code（大脑起着吗？有嗓子吗？）"; return 2; }
    play
}

rec() {
    secs="${1:-3}"
    echo "🎤 录 $secs 秒 —— **现在说话**"
    rm -f /tmp/agp-rec.raw
    # ⚠️ `timeout` 收尾（⛔ 不用 `&` + `kill`：那是子 shell，`$!` 拿不到）
    timeout "$secs" parecord --format=s16le --rate=16000 --channels=1 /tmp/agp-rec.raw 2>/dev/null
    n=$(wc -c < /tmp/agp-rec.raw)
    [ "$n" -gt 0 ] || { echo "⛔ 一点都没录到 —— 检查 WSLg 的 RDPSource"; return 2; }
    wrap_pcm /tmp/agp-rec.raw "$WAV" 16000
    echo "⭐ 录到 $n 字节 —— 放回来给你听（能听到自己 ⇒ 麦克风那条通了）"
    play
}

# ⭐⭐ 整条回路：说一句 → 它听懂 → 它回话 → **直接用喇叭放出来**（⛔ 不用点任何东西）
talk() {
    secs="${1:-3}"
    echo "🎤 说一句（录 $secs 秒）—— 说完它会直接出声回答"
    timeout "$secs" parecord --format=s16le --rate=16000 --channels=1 /tmp/agp-rec.raw 2>/dev/null
    n=$(wc -c < /tmp/agp-rec.raw)
    [ "$n" -gt 0 ] || { echo "⛔ 没录到东西"; return 2; }

    # ⭐ 服务端要的是**裸 PCM 的 base64 + 采样率** —— 和网页上那个 🎤 一模一样
    pcm_b64=$(python3 -c 'import sys,base64;print(base64.b64encode(open(sys.argv[1],"rb").read()).decode())' /tmp/agp-rec.raw)
    resp=$(curl -s --max-time 90 -X POST "http://127.0.0.1:$PORT/listen" \
        --data-urlencode "rate=16000" --data-urlencode "pcm=$pcm_b64")
    heard=$(printf '%s' "$resp" | python3 -c 'import sys,json;d=json.load(sys.stdin);print(d.get("heard",{}).get("text","") if isinstance(d.get("heard"),dict) else d.get("heard",""))' 2>/dev/null)
    reply=$(printf '%s' "$resp" | python3 -c 'import sys,json;d=json.load(sys.stdin);print(d.get("reply",""))' 2>/dev/null)
    err=$(printf '%s' "$resp" | python3 -c 'import sys,json;d=json.load(sys.stdin);print(d.get("error",""))' 2>/dev/null)

    [ -n "$err" ] && { echo "⛔ $err"; return 2; }
    echo "👂 它听到：$heard"
    [ -n "$reply" ] || { echo "⛔ 它没回话"; return 2; }
    echo "🤖 它说：$reply"
    echo "   （下面这句是它的嗓子念的，⛔ 不用点）"
    say "$reply"
}

case "${1:-}" in
    say)  shift; say "${1:-你好呀}" ;;
    rec)  shift; rec "${1:-3}" ;;
    talk) shift; talk "${1:-3}" ;;
    *) echo "用法：sh tools/audio.sh say \"一句话\" | rec [秒] | talk [秒]" ;;
esac
