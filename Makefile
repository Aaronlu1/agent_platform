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

.PHONY: help check build test run live fmt clippy layers version clean

help:
	@echo "agent_platform $(VERSION)$(DIRTY)  ($(GITREV))"
	@echo ""
	@echo "  make check     ⭐ 开工自检：编译 + 测试 + 分层体检"
	@echo "  make build     编译整个 workspace"
	@echo "  make test      只跑测试"
	@echo "  make run       跑大脑（脱机演示，不联网）"
	@echo "  make live      ⚠️ 拿真 key 打一次真模型（会花钱 / 用额度）"
	@echo "  make layers    只跑分层体检"
	@echo "  make fmt       格式化"
	@echo "  make clippy    lint"
	@echo "  make version   版本戳"
	@echo "  make clean     清掉构建产物"

# ⭐ 开工自检 —— 一条命令把"这套东西还是好的"证明一遍。
#    ⚠️ 判据是**退出码**，不是"看着没问题"（同 radxa_platform 那条）。
check: build test layers
	@echo ""
	@echo "✅ check 全过"

build:
	@cargo build --workspace

test:
	@cargo test --workspace

run:
	@cargo run -q -p agentd

# ⚠️ **不在 `make check` 里** —— 那条路必须不联网、不花钱。
# ⛔ 密钥只从环境变量读（`LLM_KEY_ENV` 说读哪个，默认 DASHSCOPE_API_KEY）。
# ⭐ 换端点/模型：`LLM_BASE_URL=… LLM_MODEL=… make live`
live:
	@cargo run -q -p brain-device --example live_chat

layers:
	@sh tools/check-layers.sh

fmt:
	@cargo fmt --all

clippy:
	@cargo clippy --workspace --all-targets -- -D warnings

version:
	@echo "$(VERSION)$(DIRTY) ($(GITREV))"

clean:
	@cargo clean
