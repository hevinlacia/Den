#!/usr/bin/env bash
# deploy.sh — Den 日常发版（统一走 ops-panel，模式同 agent-panel daily-release.sh）
#
# 流程：前端 DEN_BASE_PATH=/den/ 构建 + cargo release → 打包 tar.gz（den-server + frontend/dist）
#   → ops-panel 上传产物 → 触发部署（目标侧 releases/<version> + current symlink 切流
#   + 健康检查失败自动回退）→ 轮询终态 → 走 edge /den/ 健康确认。
# 不直接 ssh 目标机；ops-panel 侧 den 服务（host=den，192.168.6.211）+ systemd den.service
# 指向 /opt/den/current/...（unit 见 docs/deploy.md）。
#
# 用法：
#   scripts/deploy.sh                 # 全流程（构建 + 部署）
#   scripts/deploy.sh --no-build      # 直接用现有 target/release + frontend/dist 打包
#   ALLOW_DIRTY=1 ...                 # 强推未提交改动（默认拒绝：产物应来自已提交 commit）
#
# 环境变量：OPS_PANEL_URL（默认 https://edge.tail260d93.ts.net/ops-panel，edge 统一入口）
#           OPS_PANEL_SID（默认自动按服务名 den 从 /api/services 解析）
#           OPS_PANEL_TOKEN_FILE（默认 ~/.config/ops-panel/token，600，勿打印内容）
set -euo pipefail

OPS_PANEL_URL="${OPS_PANEL_URL:-https://edge.tail260d93.ts.net/ops-panel}"
OPS_PANEL_SID="${OPS_PANEL_SID:-}"
SERVICE_NAME="den"
TOKEN_FILE="${OPS_PANEL_TOKEN_FILE:-$HOME/.config/ops-panel/token}"
EDGE_BASE="${EDGE_BASE:-https://edge.tail260d93.ts.net}"
NO_BUILD=0
for arg in "$@"; do
	case "$arg" in
	--no-build) NO_BUILD=1 ;;
	*) echo "未知参数：$arg（支持 --no-build）" >&2; exit 2 ;;
	esac
done

LOCK_FILE="/tmp/den-deploy.lock"
exec 9>"$LOCK_FILE"
flock -n 9 || { echo "✗ 已有 den 部署在执行（$LOCK_FILE）；等它结束再试" >&2; exit 1; }

REPO_ROOT="$(git rev-parse --show-toplevel)"
cd "$REPO_ROOT"
BIN="$REPO_ROOT/backend/target/release/den-server"
DIST="$REPO_ROOT/frontend/dist"
GIT_SHORT="$(git rev-parse --short HEAD)"
SEMVER="$(grep -m1 '^version' backend/Cargo.toml | cut -d'"' -f2)"
step() { printf '\n\033[1;34m==> %s\033[0m\n' "$*"; }
auth() { curl -s -H "Authorization: Bearer $(cat "$TOKEN_FILE")" "$@"; }

[[ -r "$TOKEN_FILE" ]] || {
	echo "✗ 找不到 ops-panel token：$TOKEN_FILE" >&2
	echo "  获取：scp root@192.168.6.160:/etc/ops-panel/token $TOKEN_FILE && chmod 600 $TOKEN_FILE（勿打印内容）" >&2
	exit 1
}

# 0) 产物应来自已提交 commit
if [[ -n "$(git status --porcelain)" && "${ALLOW_DIRTY:-0}" != "1" ]]; then
	echo "✗ 工作区有未提交改动（产物应来自已提交 commit）。确认要部署半成品请 ALLOW_DIRTY=1 重跑。" >&2
	git status --short | head -5 >&2
	exit 1
fi

# 1) 构建
if [[ $NO_BUILD -ne 1 ]]; then
	step "前端构建（DEN_BASE_PATH=/den/，edge 子路径）"
	( cd frontend && DEN_BASE_PATH=/den/ bun run build )
	step "后端构建（cargo release）"
	( cd backend && cargo build --release )
fi
[[ -x $BIN ]] || { echo "✗ 二进制不存在：$BIN（先构建）" >&2; exit 1; }
[[ -f $DIST/index.html ]] || { echo "✗ 缺少 frontend/dist/index.html（先构建前端）" >&2; exit 1; }

# 2) 打包：tar 顶层 = den-server + frontend/dist（解到 releases/<version>/ 下，
#    systemd unit 经 /opt/den/current/{den-server,frontend/dist} 引用，布局不可改）
VERSION="v${SEMVER}-${GIT_SHORT}-$(date +%m%d%H%M)"
TARBALL="/tmp/den-${VERSION}.tar.gz"
step "打包产物 $VERSION"
STAGE="$(mktemp -d)"
cleanup() { rm -rf "$STAGE"; rm -f "$TARBALL"; }
trap cleanup EXIT
cp "$BIN" "$STAGE/den-server"
mkdir -p "$STAGE/frontend"
cp -a "$DIST" "$STAGE/frontend/dist"
tar -czf "$TARBALL" -C "$STAGE" den-server frontend

# 3) 解析 service id（按服务名，OPS_PANEL_SID 可钉死）
if [[ -z $OPS_PANEL_SID ]]; then
	OPS_PANEL_SID=$(auth -m 15 "$OPS_PANEL_URL/api/services" \
		| jq -r --arg n "$SERVICE_NAME" '.services[] | select(.name == $n) | .id')
	[[ -n $OPS_PANEL_SID && $OPS_PANEL_SID != null ]] || {
		echo "✗ ops-panel 上没有名为 $SERVICE_NAME 的服务（先在面板容器 sqlite 登记）" >&2
		exit 1
	}
fi
echo "service_id=$OPS_PANEL_SID url=$OPS_PANEL_URL"

# 4) 上传产物
step "ops-panel 上传产物"
UP=$(auth -m 300 \
	-F "version=$VERSION" \
	-F "notes=deploy $(git log -1 --format=%s | cut -c1-150)" \
	-F "uploaded_by=agent" \
	-F "file=@$TARBALL" \
	"$OPS_PANEL_URL/api/services/$OPS_PANEL_SID/artifacts")
AID=$(python3 -c 'import json,sys; print(json.load(sys.stdin)["artifact"]["id"])' <<<"$UP") \
	|| { echo "✗ 上传失败：$UP" >&2; exit 1; }
echo "artifact_id=$AID"

# 5) 触发部署 + 轮询终态（健康检查失败 ops-panel 自动切回上一版）
step "ops-panel 部署（release-symlink + 自动回退）"
DID=$(auth -m 30 -H 'Content-Type: application/json' -X POST -d "{\"artifact_id\":$AID}" \
	"$OPS_PANEL_URL/api/services/$OPS_PANEL_SID/deploy" \
	| python3 -c 'import json,sys; print(json.load(sys.stdin)["deployment_id"])')
echo "deployment_id=$DID（轮询中…）"
STATUS=""
# NAS VM 上传/解压实测可到 2.5min+，窗口给足 5min（60×5s）
for i in $(seq 1 60); do
	sleep 5
	STATUS=$(auth -m 10 "$OPS_PANEL_URL/api/deployments/$DID" \
		| python3 -c 'import json,sys; print(json.load(sys.stdin)["deployment"]["status"])')
	case "$STATUS" in success|failed|timeout|cancelled) break ;; esac
done
if [[ $STATUS != success ]]; then
	echo "✗ 部署终态：$STATUS。全量日志尾部：" >&2
	auth -m 15 "$OPS_PANEL_URL/api/deployments/$DID/log" | tail -40 >&2 || true
	echo "  回退：curl -H \"Authorization: Bearer \$(cat $TOKEN_FILE)\" -X POST -d '{}' \\" >&2
	echo "    $OPS_PANEL_URL/api/services/$OPS_PANEL_SID/rollback" >&2
	exit 1
fi
echo "终态 success"

# 6) edge 端到端确认（不直打目标机 IP）
step "edge /den/ 健康确认"
sleep 2
HEALTH=$(curl -sf -m 10 "$EDGE_BASE/den/api/health")
echo "health: $HEALTH"
echo "$HEALTH" | jq -e '.status == "ok"' >/dev/null || { echo "✗ edge 健康检查异常" >&2; exit 1; }
echo "✅ $VERSION 部署完成，入口：$EDGE_BASE/den/"
