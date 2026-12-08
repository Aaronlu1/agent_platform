"""⭐ 查 key.env 的形状 —— ⛔ **一个字符都不打印**（只看长度、CR、空白这些"形状"）。

用法：python3 -I keycheck.py <key.env 的路径>
判据（全绿才算写对）：
  ① 值长度 ≥ 20
  ② 文件里没有 CR（⚠️ 记事本存 CRLF ⇒ key 末尾多一个 \r ⇒ 会 401）
  ③ 值里没有空白/换行
  ④ 权限 600
"""

import os
import re
import sys
import time

p = sys.argv[1]
st = os.stat(p)
raw = open(p, "rb").read()

print("文件：%d 字节 · 权限 %s · 最后修改 %s" % (len(raw), oct(st.st_mode)[-3:], time.strftime("%H:%M:%S", time.localtime(st.st_mtime))))

cr = raw.count(b"\r")
if cr:
    print("CR（\\r）：⚠️ 有 %d 个 —— 记事本 CRLF 的病" % cr)
else:
    print("CR（\\r）：✅ 没有")

txt = raw.decode("utf-8", "ignore")
m = re.search("DASHSCOPE_API_KEY=([^\\n]*)", txt)
if not m:
    print("值：⛔ 找不到 DASHSCOPE_API_KEY=")
    sys.exit(1)
v = m.group(1).strip().strip("\"" + chr(39))
print("值长度：%d 字符 ⇒ %s" % (len(v), "✅ 像一把真 key" if len(v) >= 20 else "⛔ 太短（空的？）"))

ws = [c for c in v if c.isspace()]
if ws:
    print("值里有空白/换行：⚠️ 有 %d 个" % len(ws))
else:
    print("值里有空白/换行：✅ 没有")

print("权限是不是 600：%s" % ("✅ 是" if oct(st.st_mode)[-3:] == "600" else "⚠️ 不是（%s）" % oct(st.st_mode)[-3:]))
