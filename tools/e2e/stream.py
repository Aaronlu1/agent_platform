"""⭐ 验**流式界面**底下那条路（⛔ 不用麦克风、不用人说话）。

⚠️ 网页那个 `🔴 连着聊` 的节奏就是这两件事，脚本按同一个节奏来：
  ① **边喂边收**：一边喂（100 ms 一块），一边每 ~120 ms `wait_ms=0` 收一次 —— ⚠️ **两边同时**跑
     （🧪 接口第一版在这个节奏下**喂会拿到 404** —— 那个 bug 就是被这个界面逼出来的）
  ② **打断**：它刚开始答 A，就把 B 灌进去 ⇒ 服务端自己会掐掉 A（`interrupt_response: true`）

判据：
  ① 整个过程**喂一次都没拿到 404**（⭐ 这就是那个回归 bug 的判据）
  ② A 被掐了 —— 它的音频**明显没放完**（拿"同一句话单独跑一次"的量当基线）
  ③ B **全套都在**（听到 + 要说 + 音频）⇒ 掐完还接着服务你

⭐ 它是一条**真机判据**（7.6 那条"流式 + 打断"）—— ⛔ 但**不进 `make check`**：
它要 ① 大脑起着（`make serve LIVE=1`）② 密钥在环境里 ③ 联网、**花钱**。
用法：`make e2e WHAT=stream`（或直接 `python3 tools/e2e/stream.py`）。
"""

import base64
import json
import os
import struct
import sys
import threading
import time
import urllib.error
import urllib.parse
import urllib.request

# ⚠️ 服务端端口 —— ⭐ 默认跟着 `make serve`（8090）
PORT = int(os.environ.get("PORT", "8090"))
BASE = "http://127.0.0.1:%d" % PORT
API = os.environ.get("LLM_BASE_URL", "https://maas.qianwenaiapi.com/compatible-mode/v1")
KEY = os.environ.get("DASHSCOPE_API_KEY", "")

LINE_A = "请用五句话详细介绍一下北京这座城市。"
LINE_B = "换个话题：你会数数吗？请从一数到五。"

# ⭐ 出来的 wav 写哪儿 —— 默认写进仓库的 `cache/e2e/`（⚠️ `cache/` 已在 `.gitignore` 里）
#    ⚠️ 想直接听：`OUT_DIR=/mnt/c/Users/k/AppData/Local/Temp make e2e`（换成你能打开的那个目录）
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT_DIR = os.environ.get("OUT_DIR", os.path.join(ROOT, "cache", "e2e"))
os.makedirs(OUT_DIR, exist_ok=True)
OUT_WAV = os.path.join(OUT_DIR, "stream-out.wav")

if not KEY:
    sys.exit("⛔ 环境里没有 DASHSCOPE_API_KEY")


def post_form(path, fields, timeout=60):
    data = urllib.parse.urlencode(fields).encode("utf-8")
    req = urllib.request.Request(BASE + path, data=data)
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return json.loads(r.read().decode("utf-8"))
    except urllib.error.HTTPError as e:
        try:
            return json.loads(e.read().decode("utf-8"))
        except Exception:
            return {"error": "HTTP %d" % e.code}


def post_json(url, body, bearer=None):
    data = json.dumps(body, ensure_ascii=False).encode("utf-8")
    req = urllib.request.Request(url, data=data, headers={"Content-Type": "application/json"})
    if bearer:
        req.add_header("Authorization", "Bearer " + bearer)
    with urllib.request.urlopen(req, timeout=90) as r:
        return json.loads(r.read().decode("utf-8"))


def tts16(text, voice="Cherry"):
    """TTS 念一句 → **16 kHz** 裸 PCM（⭐ 那条连接只认这个）。"""
    native = API.rstrip("/").replace("/compatible-mode/v1", "/api/v1")
    j = post_json(
        native + "/services/aigc/multimodal-generation/generation",
        {"model": "qwen3-tts-flash", "input": {"text": text, "voice": voice}},
        KEY,
    )
    with urllib.request.urlopen(j["output"]["audio"]["url"], timeout=90) as r:
        wav = r.read()
    i, raw = 12, wav[44:]
    while i < len(wav):
        cid = wav[i : i + 4]
        size = struct.unpack("<I", wav[i + 4 : i + 8])[0]
        if cid == b"data":
            raw = wav[i + 8 : i + 8 + size]
            break
        i += 8 + size
    n = len(raw) // 2
    s24 = list(struct.unpack("<" + "h" * n, raw[: n * 2]))
    ratio = 24000 / 16000
    m = int(len(s24) / ratio)
    out = []
    for k in range(m):
        p = k * ratio
        a = int(p)
        f = p - a
        s0 = s24[a] if a < len(s24) else 0
        s1 = s24[a + 1] if a + 1 < len(s24) else s0
        out.append(int(round(s0 + (s1 - s0) * f)))
    return out


def feed_pcm(sid, samples, chunk=1600, gap=0.04, errors=None):
    """⭐ 100 ms 一块地喂（⚠️ 和网页那个节奏同一个量级）。"""
    raw = struct.pack("<" + "h" * len(samples), *samples)
    step = chunk * 2
    for i in range(0, len(raw), step):
        j = post_form("/talk/feed", {"id": sid, "pcm": base64.b64encode(raw[i : i + step]).decode()})
        if "error" in j and errors is not None:
            errors.append(j["error"])
        time.sleep(gap)


class Turn:
    def __init__(self):
        self.heard = ""
        self.spoken = ""
        self.secs = 0.0
        self.bytes = 0


def one_shot(samples):
    """A 单独跑一回（POST /talk · 一次一轮）—— 拿它"说完整"那段音频有多长当基线。"""
    raw = struct.pack("<" + "h" * len(samples), *samples)
    j = post_form("/talk", {"rate": "16000", "pcm": base64.b64encode(raw).decode()}, timeout=120)
    if "error" in j:
        sys.exit("⛔ 基线那次就错了：%s" % j["error"])
    return j["heard"], j["reply"], len(base64.b64decode(j["audio_wav_b64"])) / 2 / 24000


def main():
    print("① 先备好两句话的音频（TTS 合成 ⇒ 对错有已知答案）")
    a16 = tts16(LINE_A)
    b16 = tts16(LINE_B)
    print("   A「%s」⇒ %.1f s 音频" % (LINE_A, len(a16) / 16000))
    print("   B「%s」⇒ %.1f s 音频\n" % (LINE_B, len(b16) / 16000))

    print("② 基线：**A 单独跑一回**（它完整说下来有多长）")
    _, reply_a, base_secs = one_shot(a16)
    print("   A 独答：%.1f s 音频 —— 「%s」\n" % (base_secs, reply_a))

    print("③ 流式那一遍（⭐ 边喂边收 + 插话打断）")
    sid = post_form("/talk/open", {})
    if "error" in sid:
        sys.exit("⛔ 开不了：%s" % sid["error"])
    sid = sid["id"]
    t0 = time.time()
    events = []
    feed_errors = []
    feeds_lock = threading.Lock()

    def poller():
        while not stop.is_set():
            j = post_form("/talk/events", {"id": sid, "wait_ms": "0"}, timeout=30)
            with feeds_lock:
                for e in j.get("events", []):
                    events.append((time.time() - t0, e))
                if "error" in j:
                    feed_errors.append("收：" + j["error"])
            time.sleep(0.12)

    stop = threading.Event()
    th = threading.Thread(target=poller, daemon=True)
    th.start()
    time.sleep(0.3)

    feed_pcm(sid, a16, errors=feed_errors)                      # A 灌进去
    post_form("/talk/feed", {"id": sid, "ms": "1500"})          # 补静音
    print("   喂完 A（%.2f s）—— 等它开口" % (time.time() - t0))

    # ⭐⭐ **一看到它开始答 A，马上把 B 灌进去**（这就是"插话"）
    t_wait = time.time()
    while time.time() - t_wait < 25:
        with feeds_lock:
            got_audio = any(e["kind"] == "audio" for _, e in events)
        if got_audio:
            break
        time.sleep(0.1)
    t_feed_b = time.time() - t0
    print("   ⭐ 它在答 A 了（%.2f s）⇒ **现在把 B 灌进去**（插话）" % t_feed_b)
    # ⚠️ 插话这一路**不再按 40 ms 放慢**：服务端出音频比实时快好几倍（🧪 4.9 s 的音频 ~1 s 就出完），
    #    慢吞吞地喂根本赶不上那个窗口。⭐ 一口气灌进去才可能落在"它还在说"的那一小段里。
    feed_pcm(sid, b16, gap=0.0, errors=feed_errors)
    post_form("/talk/feed", {"id": sid, "ms": "1500"})
    print("   B 也喂完了（%.2f s）—— 收着看" % (time.time() - t0))

    # 等 B 那一轮也 complete（或者 40 s）
    t_wait = time.time()
    while time.time() - t_wait < 40:
        with feeds_lock:
            if sum(1 for _, e in events if e["kind"] == "done") >= 2:
                break
        time.sleep(0.2)
    time.sleep(1.0)
    stop.set()
    th.join(timeout=3)
    post_form("/talk/close", {"id": sid})

    # ── 把事件按时序摊开、按 `done` 切成两轮 ──
    turns, cur = [], Turn()
    timeline = []
    for t, e in events:
        k = e["kind"]
        timeline.append("%7.2f  %-7s %s" % (t, k, (e.get("text") or "")[:28]))
        if k == "heard":
            cur.heard = e["text"]
        elif k == "spoken":
            cur.spoken = e["text"]
        elif k == "audio":
            cur.bytes += len(base64.b64decode(e["pcm_b64"]))
            cur.secs = cur.bytes / 2 / 24000
        elif k == "done":
            turns.append(cur)
            cur = Turn()

    print("\n═══ 时序（⭐ 前 12 条 + 每个 done）═══")
    for i, line in enumerate(timeline):
        if i < 12 or "done" in line:
            print("   " + line)

    print("\n═══ 判据 ═══")
    ok = True

    # ① 喂一次都没被挡（⭐ 这就是那个回归 bug 的判据）
    o1 = not feed_errors
    print("   ① 边喂边收时**一次都没被挡**：%s%s" % ("✅" if o1 else "⛔ ", "" if o1 else feed_errors[:3]))
    ok = ok and o1

    # ② A 被掐了
    if not turns:
        print("   ⛔ 一轮都没收到")
        return 2
    a = turns[0]
    # ⚠️ 阈值取 0.4：模型每次答的长短**会变**（同一句话 7.4 s 和 2.8 s 都出现过）⇒
    #    ⛔ 差一点点不算数。⭐ 所以 A 用一个**注定很长**的问题，掐断之后应该**只剩零头**。
    cut = a.secs < base_secs * 0.4
    print("   ② A 被掐了（没让它说完）：%s —— A 只出了 %.1f s 音频，独答基线 %.1f s（%.0f%%）"
          % ("✅" if cut else "⚠️ 没有", a.secs, base_secs, 100 * a.secs / max(base_secs, 0.01)))
    print("      （A 的「要说」那句：%s）" % ("⚪ 没来（被掐在开头）" if not a.spoken else a.spoken[:40]))
    ok = ok and cut

    # ③ B 全套都在
    if len(turns) < 2:
        print("   ⛔ 第二句没得到完整的回答（只有 %d 轮）" % len(turns))
        return 2
    b = turns[1]
    o3 = bool(b.heard) and bool(b.spoken) and b.bytes > 1000
    print("   ③ B 全套都在：%s —— 听到「%s」· 要说「%s」· 音频 %.1f s" % ("✅" if o3 else "⛔", b.heard, b.spoken[:30], b.secs))
    ok = ok and o3

    if b.bytes:
        import wave

        pcm = b"".join(base64.b64decode(e["pcm_b64"]) for _, e in events if e["kind"] == "audio")  # 两轮混着，只当参考
        path = OUT_WAV
        try:
            w = wave.open(path, "wb")
            w.setnchannels(1)
            w.setsampwidth(2)
            w.setframerate(24000)
            w.writeframes(pcm[-b.bytes:] if len(pcm) >= b.bytes else pcm)
            w.close()
            print("\n   ⭐ 最后那句的音频写成 %s（你可以听）" % path)
        except OSError as e:
            print("   ⚠️ 写不了 wav：%s" % e)

    return 0 if ok else 2


if __name__ == "__main__":
    sys.exit(main())
