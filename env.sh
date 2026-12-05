# agent_platform 的环境设置
#
# 用法：   source ~/agent_platform/env.sh
#
# 为什么需要它（同 radxa_platform）：
#   ~/.cargo/bin（cargo / rustc）只在"**登录 shell**"才被加进 PATH（靠 ~/.profile）。
#   而**脚本 / SSH 命令 / VSCode 任务 / 非登录 shell 都读不到 ~/.profile**
#   —— 于是你就撞上 `cargo: command not found`。
#
# 注意：`source`（不是 `sh` 或 `./`）。用 `sh env.sh` 的话，export 只作用于子进程，
#       当前 shell 什么也拿不到 —— 这是新手最常踩的一个坑。

# ── PATH：用户自己装的工具都在这两个目录 ──────────────────────────
export PATH="$HOME/.local/bin:$HOME/.cargo/bin:/usr/local/bin:$PATH"

# ── 交叉编译（将来大脑要挪到板上时用）──────────────────────────
export DUCK_SYSROOT="${DUCK_SYSROOT:-$HOME/.cache/duck-sysroot}"

# ── ⛔ 大模型 API Key：⛔ **不在这里写** ───────────────────────────
# 本文件**要进版本库** —— 写进来就泄露了（红线见 cmemory/02-密钥与安全.md）。
# 真规矩：从**环境变量**或**不进库的文件**读；代码里只出现"从哪读"，不出现"是什么"。

# ── 自证：把关键工具的版本打出来，一眼就知道环境对不对 ─────────────
echo "env.sh 已加载："
for t in cargo rustc; do
    if command -v "$t" >/dev/null 2>&1; then
        printf '  %-16s %s\n' "$t" "$("$t" --version 2>&1 | head -1)"
    else
        printf '  %-16s ❌ 不在 PATH\n' "$t"
    fi
done
printf '  %-16s %s\n' "DUCK_SYSROOT" "$DUCK_SYSROOT"
