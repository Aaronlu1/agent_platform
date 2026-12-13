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
#   sh tools/audio.sh talk [秒]          # ⭐ 说一句 → 听到它的回答（整条回路 · 走大脑）
#   sh tools/audio.sh rtalk [秒] [轮]    # ⭐⭐ 同上，但走**那条 realtime 会话**（⛔ 不经过大脑）
#                                        #     ⚠️ 而且**一条会话连着聊**（同一条开着不换）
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
    # ⚠️⚠️ **"放完了"必须是真放完了** —— 🧪 2026-12-13 用户抓到的：原来这句**不管成没成都会打印**
    #    （PowerShell 输出被 `>/dev/null 2>&1` 全丢了、退出码也没看）⇒ ⭐ 那正是本仓库最忌讳的
    #    "**判据自己会说谎**"：屏幕上写着"放完了"，耳朵里是静音，**两头对不上**。
    #    ⭐ 现在把**退出码**和**它说的话**都摆出来（同 `cmemory/02` 那条"出错要把原话带上"）。
    # ⭐⭐ 用 **WPF MediaPlayer**（Media Foundation）—— 🧪 2026-12-13 用户实测：
    #    老那条 `Media.SoundPlayer`（WinMM）在他这台机器上**静悄悄什么都不放**，
    #    ⚠️ 而退出码还是 **0**（"假装成功"就是这么来的）；换成这条 ⇒ **听见了** ✓
    #    ⭐ 而它和**浏览器**是同一族 API —— 这就解释了"网页放得出声、命令行放不出"。
    # ⚠️ 它是**异步**的（Play 立刻返回）⇒ ⛔ 不能"放完就返回"，得按 wav 头算时长**等它放完**
    #    （不然脚本一退出，声音就断在半路）。
    ms=$(python3 -I -c 'import struct,sys
b=open(sys.argv[1],"rb").read()
r=struct.unpack("<I",b[24:28])[0]; c=struct.unpack("<H",b[22:24])[0]; w=struct.unpack("<H",b[34:36])[0]
print(int((len(b)-44)/(r*c*w/8)*1000))' "$WAV" 2>/dev/null || echo 3000)
    # ⚠️⚠️ **每次换一个独一无二的文件名再放** —— 🧪 2026-12-13 用户：`make say` / `make wake`
    #    听着"**一直是同一段**"。病根候选：Windows 的媒体栈**按路径缓存**（我们一直重用
    #    `agp-audio.wav`）⇒ ⭐ 换个新路径最省事，也从根上避开缓存（代价：拷一份，几百 KB）。
    F="$WAV.$$.$(date +%s%N).wav"
    cp "$WAV" "$F" 2>/dev/null || F="$WAV"
    err=$("$PS" -NoProfile -Command \
        "Add-Type -AssemblyName PresentationCore; \$ErrorActionPreference='Stop'; \$m = New-Object System.Windows.Media.MediaPlayer; \$m.Open([uri]'$(win_path "$F")'); \$m.Play(); Start-Sleep -Milliseconds $((ms + 600)); \$m.Close()" 2>&1)
    rc=$?
    [ "$F" = "$WAV" ] || rm -f "$F"
    if [ "$rc" -ne 0 ]; then
        echo "⛔ 放不出来（PowerShell 退出码 $rc）：$(printf '%s' "$err" | head -3 | tr '\n' ' ')"
        echo "   ⚠️ 对着查（都是 **Windows 那侧**的事）：静音/音量？默认输出设备对吗（声卡/HDMI）？"
        return 2
    fi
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
    # ⚠️⚠️ **别悄悄兜底** —— 🧪 2026-12-13 用户：两次 `make say T=…` 听到的是同一段、字节数也一模一样。
    #    病根：原来写的是 `say "${1:-你好呀}"` ⇒ **T 没传进来时它默默念了「你好呀」**，
    #    而屏幕上一点异样都没有（⭐ 于是"明明换了文本却还是那段"）。⇒ 现在**明确报错**，
    #    并把**它到底收到什么**打出来（长度 + 头几个字 —— ⭐ 这样一眼就能看出 T 有没有传到）。
    if [ -z "$t" ]; then
        echo "⛔ 没给要说的话 —— 用法：make say T=\"一句话\""
        echo "   ⚠️ 对着查：① 等号两边⛔ 不能有空格（要写 T=\"…\"）② 在 make 那条命令里给，⛔ 不是先 export"
        return 2
    fi
    echo "（要念的是 ${#t} 个字：$(printf '%s' "$t" | cut -c1-12)…）"
    enc=$(python3 -c 'import sys,urllib.parse;print(urllib.parse.quote(sys.argv[1]))' "$t")
    # ⚠️⚠️ **落盘用独一无二的路径** —— 🧪 2026-12-13 用户实测：CLI 的 URL 明明是对的
    #    （`…%94%B2%E7%94%B2%E7%94%B2` = 甲甲甲）、HTTP 也是 **200**，可拿到的**一直是同一份旧文件**
    #    （130604 字节、两次指纹一模一样）⇒ ⭐ 先把这个共享路径（`agp-audio.wav`）整类原因排除掉。
    WAV="$WIN_TMP/agp-say-$$-$(date +%s%N).wav"
    code=$(curl -s --max-time 60 -o "$WAV" -w '%{http_code}' "http://127.0.0.1:$PORT/say?t=$enc")
    # ⭐ 把"我到底请求了什么、拿回了什么"打出来 —— 🧪 2026-12-13：文本明明传进来了，
    #    两次拿回的东西却一样（130604 字节 = 「你好呀」那段）⇒ ⭐ 不打印这个根本看不出是哪一环错。
    echo "   （URL 末尾 …$(printf '%s' "$enc" | tail -c 24) · HTTP $code · 拿到 $(wc -c < "$WAV" 2>/dev/null || echo 0) 字节 · 指纹 $(md5sum < "$WAV" 2>/dev/null | cut -c1-8)）"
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
    # ⚠️⚠️ **别把 PCM 塞进命令行参数** —— 🧪 2026-12-13 真踩过（用户一按就复现）：
    #    Linux **单个参数**的顶是 `MAX_ARG_STRLEN` = 131072 字节 ⇒ 🧪 算一下就知道为什么以前没露：
    #      **3 秒**：96000 字节 PCM ⇒ base64 **128000 字符** —— **刚好没超**（所以 `S=3` 一直好用）
    #      **5 秒**：160000 字节 ⇒ base64 **213336 字符** ⇒ `curl: Argument list too long`
    #    ⚠️ 而且那个错是 **curl 还没发出去**时就报的（看着像"网络坏了"，其实是参数太长）。
    #    ⭐ 修法：base64 **先落盘**，让 curl **自己读文件**（⛔ 不进 argv）。
    pcm_b64=$(python3 -c 'import sys,base64;print(base64.b64encode(open(sys.argv[1],"rb").read()).decode())' /tmp/agp-rec.raw)
    printf '%s' "$pcm_b64" > /tmp/agp-pcm.b64
    resp=$(curl -s --max-time 90 -X POST "http://127.0.0.1:$PORT/listen" \
        --data-urlencode "rate=16000" --data-urlencode "pcm@/tmp/agp-pcm.b64")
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

# ⭐⭐ **第二条语音路**（那条 realtime 会话）—— ⚠️ 和上面 `talk` 的三点不一样：
#
# | | `talk`（旧那条） | **`rtalk`（这条）** |
# |---|---|---|
# | 谁在答 | ⭐ **我们的大脑**（ASR → 想 → 工具/记忆/人格 → TTS） | ⭐ **那条会话自己**（⛔ 没有工具/记忆/人格） |
# | 声音是谁的 | 我们另外合成的（`/say`） | ⭐ **它自己给的那段**（⛔ 不用再打一次 TTS） |
# | 会话 | ⚠️ **每一轮都是新的一条** | ⭐⭐ **一条连着开**（能连着聊、能打断） |
#
# ⚠️ 它走的是 `/talk/open` → `/feed` → `/events` → `/close` 那一组 ——
#    ⛔ 不是 `/talk`（那个是"一次一轮"的便利包，压根没法连着聊）。
# ⛔ 服务端得配了那条会话（`make serve LIVE=1` + 密钥在环境里）。
rtalk() {
    secs="${1:-3}"
    turns="${2:-2}"

    # ① 开一条会话，拿一个号 —— 后面每一轮都用**同一个号**
    # ⚠️ 出错要**说清是哪种病**（🧪 2026-12-13：原来那句话把"服务端没起"和"没配那条会话"
    #    说成了一样 —— 用户按着它查了半天。⭐ 同 `cmemory/02` 那条：`401` 和 `403` 形状不一样）
    open=$(curl -s --max-time 30 -w '\n%{http_code}' -X POST "http://127.0.0.1:$PORT/talk/open" 2>/dev/null)
    code=$(printf '%s' "$open" | tail -n1)
    body=$(printf '%s' "$open" | sed '$d')
    id=$(printf '%s' "$body" | python3 -c 'import sys,json;print(json.load(sys.stdin).get("id",""))' 2>/dev/null)
    case "$id" in
        ""|*[!0-9]*)
            why=$(printf '%s' "$body" | python3 -c 'import sys,json;print(json.load(sys.stdin).get("error",""))' 2>/dev/null)
            echo "⛔ 开不了那条会话（HTTP $code）"
            [ -n "$why" ] && echo "   ⭐ 服务端原话：$why"
            echo "   ⚠️ 对着查：000/couldn't connect = **服务端没起**（另开窗口 make serve LIVE=1）"
            echo "              503 = 起了但**没配那条会话**（那个窗口有密钥吗？）"
            return 2
            ;;
    esac
    echo "⭐ 会话开着（号 $id）—— 连着说 $turns 轮，⛔ 中途不换会话"

    i=1
    while [ "$i" -le "$turns" ]; do
        echo
        echo "── 第 $i 轮（录 $secs 秒 —— **现在说话**）──"
        timeout "$secs" parecord --format=s16le --rate=16000 --channels=1 /tmp/agp-rec.raw 2>/dev/null
        n=$(wc -c < /tmp/agp-rec.raw)
        [ "$n" -gt 0 ] || { echo "⛔ 没录到东西"; break; }

        feed_pcm "$id" /tmp/agp-rec.raw || break
        # ⭐⭐ 末尾**必须补静音** —— 服务端 VAD 靠「静音 800 ms」判"说完了"（⛔ 不补它一直等）
        curl -s --max-time 30 -X POST "http://127.0.0.1:$PORT/talk/feed" \
            --data-urlencode "id=$id" --data-urlencode "ms=1500" >/dev/null

        collect_turn "$id" && play
        i=$((i + 1))
    done

    curl -s --max-time 10 -X POST "http://127.0.0.1:$PORT/talk/close" --data-urlencode "id=$id" >/dev/null
    echo "⭐ 会话关了（⛔ 没留半死的连接）"
}

# 灌一段裸 PCM：**100 ms 一块**（⚠️ 和探针里同一个节奏 —— ⛔ 别一口气灌完，那不像说话）
feed_pcm() {
    python3 - "$1" "$2" "$PORT" <<'PY'
import base64, sys, urllib.parse, urllib.request
sid, raw, port = sys.argv[1], sys.argv[2], sys.argv[3]
data = open(raw, "rb").read()
chunk = 3200          # 100 ms @ 16 kHz（1600 样本）
n = 0
for i in range(0, len(data), chunk):
    body = urllib.parse.urlencode({"id": sid, "pcm": base64.b64encode(data[i:i + chunk]).decode()}).encode()
    r = urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:%s/talk/feed" % port, data=body), timeout=30)
    if r.status != 200:
        sys.exit("⛔ 灌不进去：%s" % r.read().decode())
    n += 1
print("   灌了 %d 块（%d 字节）" % (n, len(data)))
PY
}

# ⭐ 收**一轮**：打印它听到的/要说的，把音频攒成 wav（⭐ 它自己那段声音）—— 交给上面的 `play`
collect_turn() {
    python3 - "$1" "$PORT" "$WAV" <<'PY'
import base64, json, sys, time, urllib.parse, urllib.request, wave
sid, port, out = sys.argv[1], sys.argv[2], sys.argv[3]
heard = spoken = ""
pcm = bytearray()
done = False
t0 = time.time()
while not done and time.time() - t0 < 40:
    body = urllib.parse.urlencode({"id": sid, "wait_ms": "2000"}).encode()
    r = json.loads(urllib.request.urlopen(urllib.request.Request("http://127.0.0.1:%s/talk/events" % port, data=body), timeout=60).read())
    if "error" in r:
        sys.exit("⛔ " + r["error"])
    for e in r.get("events", []):
        k = e.get("kind")
        if k == "heard":
            heard = e["text"]
        elif k == "spoken":
            spoken = e["text"]
        elif k == "audio":
            pcm.extend(base64.b64decode(e["pcm_b64"]))
        elif k == "done":
            done = True
print("   👂 它听到：%s" % heard)
print("   🤖 它说：%s" % spoken)
if not pcm:
    sys.exit("⛔ 这一轮没收到音频")
w = wave.open(out, "wb")
w.setnchannels(1); w.setsampwidth(2); w.setframerate(24000)   # ⭐ 出来的是 24 kHz
w.writeframes(bytes(pcm)); w.close()
print("   （⭐ 这是**它自己**那段声音，%d 字节 ≈ %.1f s）" % (len(pcm), len(pcm) / 2 / 24000))
PY
}

case "${1:-}" in
    say)   shift; say "${1:-你好呀}" ;;
    rec)   shift; rec "${1:-3}" ;;
    talk)  shift; talk "${1:-3}" ;;
    rtalk) shift; rtalk "${1:-3}" "${2:-2}" ;;
    *) echo "用法：sh tools/audio.sh say \"一句话\" | rec [秒] | talk [秒] | rtalk [秒] [轮数]" ;;
esac
