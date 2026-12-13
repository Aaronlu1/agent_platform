"""⭐⭐ **那道"门"的判据** —— 待机时**三层都不许开**（危害最大的是"偷偷发请求"）。

## ⚠️ 为什么用**桩服务器**（⛔ 不用真服务端）
判据要由**别人**来量 —— ⛔ 不能拿"门自己的账本"证明门没干活（那等于自己给自己打分）。
⇒ 起一个**桩**（本地一个只会数请求的 HTTP 服务），⭐ **请求计数它说了算**。
⚠️ 全程**离线**：⛔ 不打模型、⛔ 不花钱、⛔ **不用麦克风**（`OPEN_CMD` 那条整条被换成打桩）。

## 四条判据（⭐ ①②③ 是"待机时"，④ 是"别让判据是死的"）
| # | 判什么 | 怎么量 |
|---|---|---|
| ① | ⛔ 待机时**不开麦克风** | `pgrep -x parecord` 该是空的 |
| ② | ⛔ 待机时**一条请求都不发** | 桩服务器上的计数该是 **0** |
| ③ | ⛔ 待机时**不空转** | 门那个进程的 **CPU 时间 ≈ 0**（阻塞地等，⛔ 不是轮询） |
| ④ | ⭐ 唤醒之后**真的会开** | 敲一下 ⇒ 桩上的计数 **≥ 1**、状态文件 `wakes=1` |

⚠️ ④ 是**负向→正向**那条纪律：⛔ 没有它，①②③ 可能只是"这门压根不会动"（假绿）。

用法：`make wake-idle`（⭐ 离线，进 `make check` 也行 —— 只是先不塞，见 README）
"""

import http.server
import json
import os
import shutil
import subprocess
import sys
import tempfile
import threading
import time

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
GATE = os.path.join(ROOT, "tools", "wake.sh")

IDLE_SECS = 4.0  # 待机观察多久
WAKE_WAIT = 15.0  # 等它醒过来最多多久


class Stub:
    """⭐ 一个只会**数请求**的桩 —— ⛔ 不打模型、⛔ 不碰麦克风。"""

    def __init__(self, cnt_path):
        self.cnt_path = cnt_path
        outer = self

        class H(http.server.BaseHTTPRequestHandler):
            def _bump(self):
                n = 0
                try:
                    n = int(open(outer.cnt_path).read())
                except OSError:
                    n = 0
                except ValueError:
                    n = 0
                with open(outer.cnt_path, "w") as f:
                    f.write(str(n + 1))

            def do_POST(self):
                self._bump()
                n = int(self.headers.get("Content-Length") or 0)
                self.rfile.read(n)
                body = json.dumps({"heard": {"text": "（桩）"}, "reply": "（桩）我听见了"}).encode()
                self.send_response(200)
                self.send_header("Content-Type", "application/json")
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def do_GET(self):
                self._bump()
                body = b"ok\n"
                self.send_response(200)
                self.send_header("Content-Length", str(len(body)))
                self.end_headers()
                self.wfile.write(body)

            def log_message(self, *a):
                pass

        self.srv = http.server.HTTPServer(("127.0.0.1", 0), H)
        self.port = self.srv.server_address[1]
        threading.Thread(target=self.srv.serve_forever, daemon=True).start()

    def count(self):
        try:
            return int(open(self.cnt_path).read())
        except OSError:
            return 0
        except ValueError:
            return 0

    def stop(self):
        self.srv.shutdown()


def cpu_ticks(pid):
    """那个进程花了多少 CPU 时间（ticks —— 100/s，Linux 默认）。⚠️ 读不到就返回 None。"""
    try:
        with open("/proc/%d/stat" % pid) as f:
            parts = f.read().rsplit(") ", 1)[1].split()
        return int(parts[11]) + int(parts[12])  # utime + stime
    except OSError:
        return None
    except (IndexError, ValueError):
        return None


def state_get(path, key):
    try:
        for line in open(path, encoding="utf-8"):
            if line.startswith(key + "="):
                return line.split("=", 1)[1].strip()
    except OSError:
        return None
    return None


def has_parecord():
    return subprocess.run(["pgrep", "-x", "parecord"], capture_output=True).returncode == 0


def main():
    tmp = tempfile.mkdtemp(prefix="agp-wake-idle-")
    fails = []
    try:
        stub = Stub(os.path.join(tmp, "count.txt"))
        state = os.path.join(tmp, "state.txt")
        env = dict(os.environ)
        env.update(
            {
                "STATE": state,
                "WAKE_SRC": "enter",
                "PORT": str(stub.port),
                # ⭐ 开门之后打**桩**（⛔ 不碰麦克风、⛔ 不打模型）
                "OPEN_CMD": "curl -s --max-time 5 -X POST http://127.0.0.1:%d/listen -d rate=16000 -d pcm=AAAA" % stub.port,
            }
        )
        gate = subprocess.Popen(
            ["sh", GATE], stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, env=env, text=True
        )
        print("⭐ 桩在 127.0.0.1:%d（⭐ 请求数由它说了算）· 门 pid=%d" % (stub.port, gate.pid))

        # ── 待机（等它把状态写出来）──
        t0 = time.time()
        while time.time() - t0 < 5 and state_get(state, "state") != "waiting":
            time.sleep(0.1)
        print("   状态：state=%s" % state_get(state, "state"))

        cpu0 = cpu_ticks(gate.pid)
        c0 = stub.count()
        parec_seen = False
        t0 = time.time()
        while time.time() - t0 < IDLE_SECS:
            if has_parecord():
                parec_seen = True
            time.sleep(0.2)
        cpu1 = cpu_ticks(gate.pid)
        c1 = stub.count()

        print("\n═══ 待机这 %.0f 秒里 ═══" % IDLE_SECS)
        # ① 不开麦克风
        ok1 = not parec_seen
        print("   ① 没开麦克风（pgrep -x parecord 空）：%s" % ("✅" if ok1 else "⛔ 有 parecord 在跑"))
        if not ok1:
            fails.append("待机时出现了录音进程")
        # ② 一条请求都不发
        ok2 = c0 == 0 and c1 == 0
        print("   ② 一条请求都没发（桩上的计数 %d → %d）：%s" % (c0, c1, "✅" if ok2 else "⛔ 它偷偷发了"))
        if not ok2:
            fails.append("待机时发了请求（桩计数 %d → %d）" % (c0, c1))
        # ③ 不空转
        d = (cpu1 - cpu0) if (cpu0 is not None and cpu1 is not None) else None
        ok3 = d is not None and d <= 5  # ≤ 5 ticks（50 ms）—— 阻塞地等就不该烧 CPU
        print("   ③ 没空转（CPU 时间 %s ticks / %.0f 秒）：%s" % (d, IDLE_SECS, "✅" if ok3 else "⛔ 在轮询？"))
        if not ok3:
            fails.append("待机时烧了 CPU（%s ticks）—— 像是在轮询" % d)

        # ── 唤醒（⭐ 负向→正向：判据不许是死的）──
        print("\n═══ 敲一下（模拟人的手指）═══")
        gate.stdin.write("\n")
        gate.stdin.flush()
        t0 = time.time()
        while time.time() - t0 < WAKE_WAIT:
            if stub.count() >= 1 and state_get(state, "wakes") == "1":
                break
            time.sleep(0.2)
        got = stub.count()
        ok4 = got >= 1 and state_get(state, "wakes") == "1"
        print("   ④ 醒了之后真的开了（桩计数 %d · 状态 wakes=%s）：%s" % (got, state_get(state, "wakes"), "✅" if ok4 else "⛔ 没开"))
        if not ok4:
            fails.append("敲了一下却没开门（桩计数 %d）" % got)

        gate.terminate()
        try:
            gate.wait(timeout=5)
        except subprocess.TimeoutExpired:
            gate.kill()
        stub.stop()
    finally:
        shutil.rmtree(tmp, ignore_errors=True)

    print()
    if fails:
        print("⛔ 门的判据挂了：")
        for f in fails:
            print("   · " + f)
        return 2
    print("✅ 门的四条判据全过（待机时**三层都没开**，而且敲一下真的会开）")
    return 0


if __name__ == "__main__":
    sys.exit(main())
