#!/bin/sh
# 分层体检：**事实"该不该在这一层"**
#
# ── 为什么要它 ──────────────────────────────────────────────────
#   本工程的中心思想是「**接口住在 core、实现在外**」——
#   换大模型供应商时 core 一个字都不该改，放哪跑（板上/宿主机）也只该是个部署决定。
#   ⭐ 那条边界**不靠自觉**：同 radxa_platform 那条「判据一律做成机械检查」。
#
# ── 三条规矩 ────────────────────────────────────────────────────
#   A · core/ 里**一个"外部世界的事实"都不许有**（http / 密钥头 / JSON 库 / 供应商）
#   B · services/ 里不许出现**具体供应商名 / 板名** —— 要读就从配置读
#   C · **依赖方向**：core ⊥ 一切 · device → core · services → core
#
# ⚠️ **注释和测试放行**（在注释里解释"为什么这样"是好事，不是越层）。
#    实现上靠"跳过行首是 // 的行" —— ⚠️ 所以**别把真代码写进块注释那种形状里**。
#
# 用法：  sh tools/check-layers.sh
#         sh tools/check-layers.sh -v      # 把命中的行也打出来

set -u
cd "$(dirname "$0")/.."

VERBOSE=0
[ "${1:-}" = "-v" ] && VERBOSE=1

bad=0

fail() {
    bad=$((bad + 1))
    printf '  ⛔ %s\n' "$1"
}

# 扫一遍：输出「文件:行号:内容」，但**跳过注释行**（行首 // 的）
scan() {
    pattern="$1"
    dir="$2"
    grep -rnE "$pattern" "$dir" 2>/dev/null | grep -vE ':[0-9]+: *//' || true
}

echo "== 分层体检 =="

# ── A · core/ 里不许有"外部世界的事实" ─────────────────────────────
echo
echo "── A · core/ 里不许有外部世界的事实 ──"
hits=$(scan 'https?://|api_key|apikey|Bearer|sk-|serde|reqwest|hyper|tokio' core/src)
if [ -n "$hits" ]; then
    fail "core/ 里出现了外部世界的痕迹："
    printf '%s\n' "$hits" | sed 's/^/      /'
else
    echo "  ✅ 干净（core 不认识网络、不认识密钥、不认识 JSON）"
fi

[ "$VERBOSE" = "1" ] && printf '     （扫的是 core/src 下所有非注释行）\n'

# ── B · services/ 里不许有具体供应商 / 板名 ────────────────────────
echo
echo "── B · services/ 里不许有具体供应商名 / 板名 ──"
hits=$(scan 'qianwen|dashscope|deepseek|moonshot|zhipu|openai|anthropic|gemini|ollama|radxa|rk3566|rk3568' services)
if [ -n "$hits" ]; then
    fail "services/ 里写死了外部世界的名字（要读就从配置读）："
    printf '%s\n' "$hits" | sed 's/^/      /'
else
    echo "  ✅ 干净"
fi

# ── C · 依赖方向 ──────────────────────────────────────────────────
echo
echo "── C · 依赖方向 ──"

# C1 · core 必须零依赖
core_deps=$(sed -n '/^\[dependencies\]/,/^\[/p' core/Cargo.toml | grep -vE '^\[|^$' || true)
if [ -n "$core_deps" ]; then
    fail "core/ 有依赖（零依赖是硬要求）："
    printf '%s\n' "$core_deps" | sed 's/^/      /'
else
    echo "  ✅ core 零依赖"
fi

# C2 · device 必须依赖 core，且⛔ 不依赖任何 services
if grep -q 'brain-core' device/Cargo.toml 2>/dev/null; then
    echo "  ✅ device → core"
else
    fail "device/ 没有依赖 brain-core（接口在 core，实现要指着它）"
fi

# C3 · services 必须依赖 core；⛔ 不许出现 device 之外的越层
for d in services/*/; do
    [ -f "$d/Cargo.toml" ] || continue
    if grep -q 'brain-core' "$d/Cargo.toml"; then
        echo "  ✅ ${d%/} → core"
    else
        fail "${d%/} 没有依赖 brain-core"
    fi
done

# C4 · ⛔ 谁都别反向依赖 —— core / device 里不许出现 services 的包名
rev=$(scan 'agentd' core/src device/src)
if [ -n "$rev" ]; then
    fail "core/ 或 device/ 里提到了服务层（方向反了）："
    printf '%s\n' "$rev" | sed 's/^/      /'
else
    echo "  ✅ 没有反向依赖"
fi

# ── 结论 ──────────────────────────────────────────────────────────
echo
if [ "$bad" -eq 0 ]; then
    echo "  结论：✅ 三条都过"
    exit 0
fi
echo "  结论：⛔ $bad 处不合格"
exit 2
