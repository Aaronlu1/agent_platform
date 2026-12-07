#!/bin/sh
# 分层体检：**事实"该不该在这一层"**
#
# ── 为什么要它 ──────────────────────────────────────────────────
#   本工程的中心思想是「**接口住在 core、实现在外**」——
#   换大模型供应商时 core 一个字都不该改，放哪跑（板上/宿主机）也只该是个部署决定。
#   ⭐ 那条边界**不靠自觉**：同 radxa_platform 那条「判据一律做成机械检查」。
#
# ── 四条规矩 ────────────────────────────────────────────────────
#   A · core/ 里**一个"外部世界的事实"都不许有**（http / 密钥头 / JSON 库 / 供应商）
#   B · services/ 里不许出现**具体供应商名 / 板名** —— 要读就从配置读
#   C · **依赖方向**：core ⊥ 一切 · device → core · services → core
#   D · ⭐ core/ 里不许出现【**形态名词**】—— ⛔ 那是"这个身体长什么样"，属于**场景**
#
# ⚠️ **注释和测试放行**（在注释里解释"为什么这样"是好事，不是越层）。
#    实现上靠"跳过行首是 // 的行" —— ⚠️ 所以**别把真代码写进块注释那种形状里**。
#    ⭐ D 条**另外再跳过 `#[cfg(test)]` 之后的部分**（判据里造假数据是好事，
#      ⛔ 只要别把真身体的词汇写进 core 的**实现**里）。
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

# ⭐ 扫 core/ 的**生产代码**（D 条用）：⛔ 注释放行 · ⛔ `#[cfg(test)]` 之后全放行
#
# ⚠️ 为什么测试放行：判据里造几个"像那么回事"的假工具名**是好事**
#    （⛔ 不许把真身体的词汇抄进 core 的**实现**里，但那不包括测试里造的假数据）。
scan_code() {
    pattern="$1"
    for f in core/src/*.rs; do
        awk -v pat="$pattern" '
            /#\[cfg\(test\)\]/ { exit }      # 测试代码到此为止，后面不看
            /^[ \t]*\/\//      { next }      # 注释（含 /// 与 //!）放行
            $0 ~ pat { printf "%s:%d: %s\n", FILENAME, FNR, $0 }
        ' "$f"
    done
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

# ── D · ⭐ core/ 里不许出现【形态名词】 ─────────────────────────────
#
# ⚠️ 抓的是"**这个身体长什么样**"那类词：`hand` / `arm` / `leg` / `knee` / `ankle` /
#    `walk` / `head` / `stand` / `foot` / `finger` / `gesture` / `skate` …（还有中文的 手/腿/双足）。
#
# ⭐ 为什么这条重要（起因：用户 2026-12-06 —— *"后续的硬件会有差异，
#    比如小小白是有手的，我的落地应用不一定有手"*）：
#    那些词**全是"双足 + 双臂"那个形态的词汇** ⇒ 写进 `core` 就等于
#    **"场景假设混进了平台层"**（按 `radxa_platform/cmemory/09-软件架构` 那把尺子）。
#    ⇒ 换一个落地应用（轮式 / 没有手 / 只有屏幕）就得**回来改 core**，⛔ 那正是要避免的。
#
# ⭐ 判决标准一句话：**"有手没手"是【场景】的差异，⛔ 不是【平台】的规定。**
#    ⇒ 那些词该出现在**场景那一份目录**里（现在是 `device::scenario` 那两个样例），⛔ 不是这儿。
#
# ⚠️ 同类的还有一次（2026-12-07）：**`Persona::default()` 里写死过「小小白」**——
#    「你是谁」也是场景 / 产品的事 ⇒ 已经搬走（`device::scenario::{xiaoxiaobai_persona, microduck_persona}`）。
#    ⛔ 而「产品名」这条**没有机械判据**（名字列不完）—— 只能靠人，或者靠**这条 D 的同类推理**。
echo
echo "── D · core/ 里不许有形态名词（那是场景的事）──"
# ⚠️ 词边界要**自己写**：`stand` 不该命中 `understand`、`head` 不该命中 `header`
shape_pat='(^|[^a-zA-Z])(hand|hands|arm|arms|leg|legs|knee|ankle|walk|walking|head|stand|standing|foot|feet|finger|gesture|gestures|skate|gymnastics|wheel|wheels|wave|bow|cheer|stretch)([^a-zA-Z]|$)'
hits=$(scan_code "$shape_pat")
if [ -n "$hits" ]; then
    fail "core/ 的实现代码里出现了形态名词（那属于【场景】，该写在场景那份目录里）："
    printf '%s\n' "$hits" | sed 's/^/      /'
    echo "      ⚠️ 判据见 docs/架构与数据流.md 第 1 节；场景那两份样例在 device/src/scenario.rs"
else
    echo "  ✅ 干净（core 不认识「有手没手」—— 它只知道「下发的动作名」这回事）"
fi

[ "$VERBOSE" = "1" ] && printf '     （扫的是 core/src 下、【注释和 #[cfg(test)] 之后】以外的行）\n'

# ── 结论 ──────────────────────────────────────────────────────────
echo
if [ "$bad" -eq 0 ]; then
    echo "  结论：✅ 四条都过"
    exit 0
fi
echo "  结论：⛔ $bad 处不合格"
exit 2
