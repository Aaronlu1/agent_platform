"""⭐ 端到端验**持续那一组**（`/talk/open` → `/feed` → `/events` → `/close`）。

⚠️ 这就是 `make rtalk` 走的那条路（⛔ 只差"用麦克风录"那一步）。

做法（⭐ 不用麦克风、不用人说话 —— 输入音频是我们自己 TTS 合成的 ⇒ 对错有已知答案）：
  ① 让 TTS 念**两句已知的话**（24 kHz）→ 重采成 16 kHz
  ② `POST /talk/open` 拿一个号
  ③ 每一轮：`/talk/feed`（100 ms 一块地灌）+ `/talk/feed ms=1500`（补静音）→ `/talk/events` 收齐
  ④ `POST /talk/close`
判据：
  ① **两轮**都听对了那句已知的话
  ② 两轮都有话说、都有音频
  ③ 最后把音频拼成 wav，写出来（⭐ 你可以直接听**它自己**那段声音）

⭐ 它是一条**真机判据**（"一条会话能连着聊两轮"那条）—— ⛔ 但**不进 `make check`**：
它要 ① 大脑起着（`make serve LIVE=1`）② 密钥在环境里 ③ 联网、**花钱**。
用法：`make e2e WHAT=rtalk`（或直接 `python3 tools/e2e/rtalk.py`）。
"""

import base64
import json
import os
import struct
import sys
import urllib.parse
import urllib.request

# ⚠️ 服务端端口 —— ⭐ 默认跟着 `make serve`（8090）
PORT = int(os.environ.get("PORT", "8090"))
BASE = os.environ.get("LLM_BASE_URL", "https://maas.qianwenaiapi.com/compatible-mode/v1")
KEY = os.environ.get("DASHSCOPE_API_KEY", "")
LINES = ["你好呀，请用一句话回答：今天天气怎么样？", "再问一句：你会数数吗？请从一数到五。"]
# ⭐ 出来的 wav 写哪儿 —— 默认写进仓库的 `cache/e2e/`（⚠️ `cache/` 已在 `.gitignore` 里）
#    ⚠️ 想直接听：`OUT_DIR=/mnt/c/Users/k/AppData/Local/Temp make e2e`（换成你能打开的那个目录）
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT_DIR = os.environ.get("OUT_DIR", os.path.join(ROOT, "cache", "e2e"))
os.makedirs(OUT_DIR, exist_ok=True)
OUT_WAV = os.path.join(OUT_DIR, "rtalk-out.wav")

if not KEY:
    sys.exit("⛔ 环境里没有 DASHSCOPE_API_KEY")


def post_json(url, body, bearer=None):
    data = json.dumps(body, ensure_ascii=False).encode("utf-8")
    req = urllib.request.Request(url, data=data, headers={"Content-Type": "application/json"})
    if bearer:
        req.add_header("Authorization", "Bearer " + bearer)
    with urllib.request.urlopen(req, timeout=90) as r:
        return json.loads(r.read().decode("utf-8"))


def post_form(path, fields, timeout=60):
    data = urllib.parse.urlencode(fields).encode("utf-8")
    req = urllib.request.Request("http://127.0.0.1:%d%s" % (PORT, path), data=data)
    with urllib.request.urlopen(req, timeout=timeout) as r:
        return json.loads(r.read().decode("utf-8"))


def tts_pcm16(text, voice="Cherry"):
    """TTS 念一句 → 裸 PCM（i16，24 kHz）。"""
    native = BASE.rstrip("/").replace("/compatible-mode/v1", "/api/v1")
    j = post_json(
        native + "/services/aigc/multimodal-generation/generation",
        {"model": "qwen3-tts-flash", "input": {"text": text, "voice": voice}},
        KEY,
    )
    url = j["output"]["audio"]["url"]
    with urllib.request.urlopen(url, timeout=90) as r:
        wav = r.read()
    assert wav[:4] == b"RIFF", "TTS 回来的不是 wav"
    i = 12
    raw = wav[44:]
    while i < len(wav):
        cid = wav[i : i + 4]
        size = struct.unpack("<I", wav[i + 4 : i + 8])[0]
        if cid == b"data":
            raw = wav[i + 8 : i + 8 + size]
            break
        i += 8 + size
    n = len(raw) // 2
    return list(struct.unpack("<" + "h" * n, raw[: n * 2])), 24000


def resample(pcm, frm, to):
    if frm == to:
        return pcm
    ratio = frm / to
    out_n = int(len(pcm) / ratio)
    out = []
    for i in range(out_n):
        pos = i * ratio
        a = int(pos)
        frac = pos - a
        s0 = pcm[a] if a < len(pcm) else 0
        s1 = pcm[a + 1] if a + 1 < len(pcm) else s0
        out.append(int(round(s0 + (s1 - s0) * frac)))
    return out


def feed(sid, pcm16):
    """⭐ 100 ms 一块地灌（⚠️ 和探针里同一个节奏 —— 一口气灌完不像说话）。"""
    raw = struct.pack("<" + "h" * len(pcm16), *pcm16)
    chunk = 3200  # 100 ms @ 16 kHz
    n = 0
    for i in range(0, len(raw), chunk):
        r = post_form("/talk/feed", {"id": sid, "pcm": base64.b64encode(raw[i : i + chunk]).decode()})
        if "error" in r:
            sys.exit("⛔ 灌不进去：%s" % r["error"])
        n += 1
    # ⭐⭐ 末尾**必须补静音** —— 服务端 VAD 靠「静音 800 ms」判"说完了"
    r = post_form("/talk/feed", {"id": sid, "ms": "1500"})
    if "error" in r:
        sys.exit("⛔ 补静音失败：%s" % r["error"])
    return n


def collect_turn(sid, limit_s=40):
    """收一轮：返回 (heard, spoken, pcm_bytes, 等了多少秒)。"""
    heard = spoken = ""
    pcm = bytearray()
    t0 = __import__("time").time()
    while True:
        r = post_form("/talk/events", {"id": sid, "wait_ms": "2000"}, timeout=90)
        if "error" in r:
            sys.exit("⛔ 收事件出错：%s" % r["error"])
        for e in r.get("events", []):
            k = e.get("kind")
            if k == "heard":
                heard = e["text"]
            elif k == "spoken":
                spoken = e["text"]
            elif k == "audio":
                pcm.extend(base64.b64decode(e["pcm_b64"]))
            elif k == "done":
                return heard, spoken, bytes(pcm), __import__("time").time() - t0
        if __import__("time").time() - t0 > limit_s:
            sys.exit("⛔ 这一轮 %d s 内没收完（⚠️ 这条会话可能没在服务第二轮）" % limit_s)


def main():
    print("① 开一条会话（⭐ 只开**一次**，两轮都用它）")
    r = post_form("/talk/open", {})
    if "error" in r:
        sys.exit("⛔ 开不了：%s" % r["error"])
    sid = r["id"]
    print("   号 %s\n" % sid)

    results = []
    for i, line in enumerate(LINES, 1):
        print("═══ 第 %d 轮 ═══" % i)
        pcm24, rate = tts_pcm16(line)
        pcm16 = resample(pcm24, rate, 16000)
        print("① TTS 念「%s」⇒ %d 样本 @16k" % (line, len(pcm16)))
        n = feed(sid, pcm16)
        print("② 灌了 %d 块 + 1.5 s 静音" % n)
        heard, spoken, pcm, secs = collect_turn(sid)
        print("③ 👂 它听成：%s" % heard)
        print("   🤖 它要说：%s" % spoken)
        print("   音频 %d 字节（%.1f s @24k）· 等了 %.1f s\n" % (len(pcm), len(pcm) / 2 / 24000, secs))
        results.append((line, heard, spoken, pcm))

    print("④ 关（⭐ 收干净，⛔ 不留半死的连接）")
    r = post_form("/talk/close", {"id": sid})
    print("   %s\n" % ("✅ 关了" if r.get("ok") else r))

    print("═══ 判据 ═══")
    ok_all = True
    for i, (line, heard, spoken, pcm) in enumerate(results, 1):
        ok_h = ("天气" in heard or "你好" in heard) if i == 1 else ("数数" in heard or "一数到五" in heard)
        ok_s = bool(spoken.strip())
        ok_a = len(pcm) > 1000
        print("   第 %d 轮 ① 听对了已知的话：%s" % (i, "✅" if ok_h else "⛔ " + heard))
        print("        ② 它有话要说：%s" % ("✅" if ok_s else "⛔"))
        print("        ③ 收到音频：%s（%d 字节）" % ("✅" if ok_a else "⛔", len(pcm)))
        ok_all = ok_all and ok_h and ok_s and ok_a
    print("   ⭐ 两轮都在**同一条会话**里 ⇒ 这就是「持续双向」（⛔ 不是开两次、问两次）")

    # 把最后那轮的音频写成 wav（⭐ 它自己那段声音）
    last = results[-1][3]
    if last:
        import wave

        try:
            w = wave.open(OUT_WAV, "wb")
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(24000)
            w.writeframes(last)
            w.close()
            print("   ⭐ 写成 %s（你可以直接听它自己那段）" % OUT_WAV)
        except OSError as e:
            print("   ⚠️ 写不了 %s：%s" % (OUT_WAV, e))

    return 0 if ok_all else 2


if __name__ == "__main__":
    sys.exit(main())
