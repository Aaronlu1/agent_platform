"""⭐ 端到端验 `POST /talk`（realtime 那条）—— **不用麦克风、不用人说话**。

做法（同 examples/realtime.rs 那套"有已知答案"的验法）：
  1. 让 TTS 念一句**已知的话**（24 kHz）
  2. 重采成 16 kHz（realtime 那条只认这个）
  3. POST /talk（base64 的裸 PCM）
  4. 看回来的：`heard` 该≈那句已知的话 · `reply` 有内容 · `audio_wav_b64` 是真 wav
  5. 把 wav 写到 Windows 那边（⭐ 你可以直接听模型**自己**给的那段声音）

⭐ 它是一条**真机判据**（甲·第三步那条）—— ⛔ 但**不进 `make check`**：它要 ① 大脑起着
（`make serve LIVE=1`）② 密钥在环境里 ③ 联网、**花钱**。
用法：`make e2e WHAT=talk`（或直接 `python3 tools/e2e/talk.py`）。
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
HEARD_LINE = "你好呀，请用一句话回答：今天天气怎么样？"
# ⭐ 出来的 wav 写哪儿 —— 默认写进仓库的 `cache/e2e/`（⚠️ `cache/` 已在 `.gitignore` 里）
#    ⚠️ 想直接听：`OUT_DIR=/mnt/c/Users/k/AppData/Local/Temp make e2e`（换成你能打开的那个目录）
ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
OUT_DIR = os.environ.get("OUT_DIR", os.path.join(ROOT, "cache", "e2e"))
os.makedirs(OUT_DIR, exist_ok=True)
OUT_WAV = os.path.join(OUT_DIR, "talk-out.wav")

if not KEY:
    sys.exit("⛔ 环境里没有 DASHSCOPE_API_KEY")


def post_json(url, body, bearer=None):
    data = json.dumps(body, ensure_ascii=False).encode("utf-8")
    req = urllib.request.Request(url, data=data, headers={"Content-Type": "application/json"})
    if bearer:
        req.add_header("Authorization", "Bearer " + bearer)
    with urllib.request.urlopen(req, timeout=90) as r:
        return json.loads(r.read().decode("utf-8"))


def post_form(url, fields):
    data = urllib.parse.urlencode(fields).encode("utf-8")
    req = urllib.request.Request(url, data=data)
    with urllib.request.urlopen(req, timeout=120) as r:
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
    # 找 data 块（⚠️ 不信固定 44 字节 —— TTS 那边可能带别的块）
    i = 12
    while i < len(wav):
        cid = wav[i : i + 4]
        size = struct.unpack("<I", wav[i + 4 : i + 8])[0]
        if cid == b"data":
            raw = wav[i + 8 : i + 8 + size]
            break
        i += 8 + size
    else:
        raw = wav[44:]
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


def main():
    print(f"① TTS 念：{HEARD_LINE}")
    pcm24, rate = tts_pcm16(HEARD_LINE)
    pcm16 = resample(pcm24, rate, 16000)
    print(f"   {len(pcm24)} 样本 @24k → {len(pcm16)} 样本 @16k\n")

    body = struct.pack("<" + "h" * len(pcm16), *pcm16)
    print("② POST /talk（灌 16 kHz 裸 PCM）")
    j = post_form(
        f"http://127.0.0.1:{PORT}/talk",
        {"rate": "16000", "pcm": base64.b64encode(body).decode()},
    )
    if "error" in j:
        print("⛔ 服务端说：", j["error"])
        return 2

    heard = j.get("heard", "")
    reply = j.get("reply", "")
    wav_b64 = j.get("audio_wav_b64", "")
    print(f"   👂 它听成：{heard}")
    print(f"   🤖 它要说：{reply}")
    print(f"   音频 base64 {len(wav_b64)} 字符（约 {len(wav_b64) // 4 * 3} 字节）")

    if not wav_b64:
        print("⛔ 没回音频")
        return 2
    wav = base64.b64decode(wav_b64)
    assert wav[:4] == b"RIFF", "回来的不是 wav"
    rate = struct.unpack("<I", wav[24:28])[0]
    ch = struct.unpack("<H", wav[22:24])[0]
    print(f"   头：RIFF · {rate} Hz · {ch} 声道 · {len(wav)} 字节")
    try:
        open(OUT_WAV, "wb").write(wav)
        print(f"   ⭐ 写成 {OUT_WAV}（你可以直接听模型自己给的那段）")
    except OSError as e:
        print(f"   ⚠️ 写不了 {OUT_WAV}：{e}")

    print("\n═════ 判据 ═════")
    ok1 = "天气" in heard or "你好" in heard
    ok2 = bool(reply.strip())
    ok3 = len(wav) > 1000 and rate == 24000
    print(f"   ① 它听懂了那句已知的话：{'✅' if ok1 else '⛔'}")
    print(f"   ② 它有话要说：{'✅' if ok2 else '⛔'}")
    print(f"   ③ 音频是真 wav 而且 24 kHz：{'✅' if ok3 else '⛔'} （{rate} Hz）")
    return 0 if (ok1 and ok2 and ok3) else 2


if __name__ == "__main__":
    sys.exit(main())
