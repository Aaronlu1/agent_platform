# agent_platform —— **一个入口**
#
# ⭐ 为什么要有它（同 radxa_platform）：编译 / 测 / 体检 散在各处时，
#    没有一个"总开关"，而且"规矩靠人记得跑"。**这里只做编排** ——
#    每个目标就是一条命令，逻辑仍在各脚本 / 各 crate 里（所以改脚本不用改这里）。
#
# 用法：`make` 或 `make help` 看全部。

SHELL := /bin/bash
.DEFAULT_GOAL := help

# ⚠️ cargo/rustc 装在 ~/.cargo/bin —— 而它**只在"登录 shell"才在 PATH 里**（靠 ~/.profile）。
#     Makefile 的 recipe 跑在**非登录 shell**（同 脚本 / SSH / VSCode 任务）→
#     不显式加上，一上来就是 `cargo: command not found`（详见 env.sh 那段注释）。
export PATH := $(HOME)/.cargo/bin:$(HOME)/.local/bin:/usr/local/bin:$(PATH)

VERSION := $(shell cat VERSION)
GITREV  := $(shell git rev-parse --short HEAD 2>/dev/null || echo none)
DIRTY   := $(shell git diff --quiet 2>/dev/null && echo "" || echo -dirty)

.PHONY: help check build test run serve chat live fmt clippy layers version clean

help:
	@echo "agent_platform $(VERSION)$(DIRTY)  ($(GITREV))"
	@echo ""
	@echo "  make check     ⭐ 开工自检：编译 + 测试 + 分层体检"
	@echo "  make build     编译整个 workspace"
	@echo "  make test      只跑测试"
	@echo "  make run       跑大脑（脱机演示，不联网）"
	@echo "  make serve     ⭐ 起网页对话（127.0.0.1:8090，假大脑）"
	@echo "  make chat      ⭐ 终端对话（假大脑）"
	@echo "  make eval      ⭐⭐ 跑用例集出成绩单（⚠️ 要真模型；REPEAT=N 看稳定性）"
	@echo "  make live      ⚠️ 拿真 key 打一次真模型（会花钱 / 用额度）"
	@echo "  make say T=\"…\"   ⭐ 让它念一句（宿主机扬声器，⛔ 不用点）"
	@echo "  make talk S=3   ⭐ 说一句 → 听到它的回答（整条回路）"
	@echo "  make rtalk S=3 N=2 ⭐⭐ 同上，但走那条 realtime 会话（⛔ 不过大脑）· 一条会话连着聊 N 轮"
	@echo "  make e2e [WHAT=talk|rtalk|stream] ⭐⭐ 真机 e2e（⚠️ 要密钥 + 大脑起着 · 联网花钱）"
	@echo "  make wake        ⭐ 按需唤醒那道「门」（待机 → 敲回车 → 说一句 → 听到回答）"
	@echo "  make wake-idle   ⭐ 门的判据（离线：桩服务器量「待机时一条请求都没发」）"
	@echo "  make rec  S=3   录几秒再放回来（验麦克风）"
	@echo "  make layers    只跑分层体检"
	@echo "  make fmt       格式化"
	@echo "  make clippy    lint"
	@echo "  make version   版本戳"
	@echo "  make clean     清掉构建产物"
	@echo ""
	@echo "  ⭐ 真模型：给上面三个加 LIVE=1（要求密钥已在环境里）"
	@echo "     例：make serve LIVE=1 · make chat LIVE=1"

# ⭐ 开工自检 —— 一条命令把"这套东西还是好的"证明一遍。
#    ⚠️ 判据是**退出码**，不是"看着没问题"（同 radxa_platform 那条）。
check: build test layers features
	@echo ""
	@echo "✅ check 全过"

build:
	@cargo build --workspace

test:
	@cargo test --workspace

# ⭐ 三个前端入口。默认**假大脑**（回声）—— 今天就能跑，不用密钥、不花钱。
# ⚠️ `LIVE=1` 才用真模型（要求密钥已在环境变量里）。
LIVE ?=
LIVEARG := $(if $(LIVE),--live,)

# ⭐ **换一个身体**（场景那份样例；见 device/src/scenario.rs）。
#    xiaoxiaobai（有手）· microduck（**没有手**，两条腿 + 颈/头/嘴）
#    ⚠️ 换它**不会动 core 一个字** —— 这就是"平台"的意思。
SCENARIO ?= xiaoxiaobai
SCENARG := $(if $(filter-out xiaoxiaobai,$(SCENARIO)),--scenario $(SCENARIO),)

run:
	@cargo run -q -p agentd -- demo

# ⭐ 网页对话（⛔ 默认只听本机；要听局域网自己给 HOST=0.0.0.0，而且你知道你在干什么）
HOST ?= 127.0.0.1
PORT ?= 8090
serve:
	@cargo run -q -p agentd -- serve $(LIVEARG) $(SCENARG) --host $(HOST) --port $(PORT)

chat:
	@cargo run -q -p agentd -- chat $(LIVEARG) $(SCENARG)

# ⭐⭐ **跑用例集，出成绩单** —— 这就是"平台出决策"那件事。
# ⚠️ 它要**真模型**（假大脑不会调工具，跑出来全挂，没意义）。
#     ⭐ 评测器自己通不通，靠的是 `core::eval` 的判据（脱机、进 make check）。
# ⚠️ 用 **REPEAT=N** 看**稳定性**（同一条跑 N 遍，行为一致吗）。
REPEAT ?= 1
eval:
	@cargo run -q -p agentd -- eval $(LIVEARG) $(SCENARG) --repeat $(REPEAT)

.PHONY: eval features

# ⚠️ **不在 `make check` 里** —— 那条路必须不联网、不花钱。
# ⛔ 密钥只从环境变量读（`LLM_KEY_ENV` 说读哪个，默认 DASHSCOPE_API_KEY）。
# ⭐ 换端点/模型：`LLM_BASE_URL=… LLM_MODEL=… make live`
live:
	@cargo run -q -p brain-device --example live_chat

# ⭐ 量三个数（决定语音走甲还是走乙）—— ⚠️ 同样会花钱，也**不在 make check 里**。
# ⚠️ 没额度时它量不出结论，但**会自己认这个错**（⛔ 不甩一屏红让人以为处处都坏）。
# ⭐ WHAT 可选：all（默认）· image · tts · latency · asr · models（慢）
#    ⭐ opt —— 「丙」两个杠杆（enable_thinking / 流水线）
#    ⭐ ws  —— 「甲」第一步：验 openssl s_client 那条 WS 隧道
measure:
	@cargo run -q -p brain-device --example measure -- $(or $(WHAT),all)

.PHONY: measure

layers:
	@sh tools/check-layers.sh

# ⭐ feature 组合体检 —— ⚠️ `cargo test` 只测**默认** feature，
#    所以"别的组合编不编得过"得单独查（判据做成机械检查）。
features:
	@sh tools/check-features.sh

# ⭐ 宿主侧的**音频胶水**（⛔ 不是平台的一部分 —— 见 tools/audio.sh 的注释）。
# ⚠️ 要先起着大脑：make serve LIVE=1（默认端口 8090，跟着 PORT 走）
say:
	@sh tools/audio.sh say "$(T)"

rec:
	@sh tools/audio.sh rec $(or $(S),3)

talk:
	@sh tools/audio.sh talk $(or $(S),3)

# ⭐⭐ **第二条语音路**：走那条 realtime 会话（⛔ 不经过大脑）· ⭐ 而且**一条会话连着聊 N 轮**
#    ⚠️ 要服务端配了那条会话（`make serve LIVE=1` + 密钥在环境里）
rtalk:
	@sh tools/audio.sh rtalk $(or $(S),3) $(or $(N),2)

# ⭐⭐ **真机 e2e**（三块判据：`/talk` 一次一轮 · 持续那一组 · 流式 + 插话打断）
#    ⚠️ 要：**密钥在环境里** + **大脑起着**（另开一个窗口 `make serve LIVE=1`）
#    ⛔ **不进 `make check`** —— 那三条铁律是"不联网、不花钱"（见 tools/e2e.sh 的头部说明）
#    ⭐ 判据：三条各自印"挂在哪条判据上"· 有任何一条挂 ⇒ 退出 **2**（能当 CI 判据）
#       ⚠️ 前置没配（没密钥/大脑没起）⇒ 退出 **3**（⭐ "环境没配"和"这条路坏了"**形状不一样**）
WHAT ?=
e2e:
	@sh tools/e2e.sh $(or $(WHAT),all)

# ⭐⭐ **按需唤醒那道「门」**（宿主侧胶水 —— ⛔ 不是平台的一部分）
#    ⚠️ 要：大脑起着（另开窗口 `make serve LIVE=1`）+ 密钥在环境里 —— **开门之后**那条回路要用它们
#    ⭐ 待机时它**三层都不开**：⛔ 不开麦克风 · ⛔ 不发请求 · ⛔ 不空转（判据见下一条目标）
wake:
	@sh tools/wake.sh

# ⭐ **门的判据**（⭐ **离线**：拿一个**桩服务器**量请求数 —— ⛔ 不用麦克风、⛔ 不打模型、⛔ 不花钱）
#    ⚠️ 这一条随时能并进 `make check`（它是离线的）—— 现在先单独放着
wake-idle:
	@python3 -I tools/check-wake-idle.py

.PHONY: say rec talk rtalk e2e wake wake-idle

fmt:
	@cargo fmt --all

clippy:
	@cargo clippy --workspace --all-targets -- -D warnings

version:
	@echo "$(VERSION)$(DIRTY) ($(GITREV))"

clean:
	@cargo clean
