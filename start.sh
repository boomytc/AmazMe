#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")" && pwd)"
ROAM_BIN="$ROOT_DIR/apps/roam/src/bin.ts"
MAC_DIR="$ROOT_DIR/apps/roam-mac"
DERIVED_DATA="$MAC_DIR/build/dd"
APP_NAME="AmazMe Dev"
APP_BUNDLE="$DERIVED_DATA/Build/Products/Debug/${APP_NAME}.app"
AMAZME_PORT_SET="${AMAZME_PORT:+1}"
AMAZME_PORT="${AMAZME_PORT:-8899}"
MIN_NODE_MAJOR=26
MIN_NODE_MINOR=15
MIN_NODE_PATCH=1

node_meets_minimum() {
	local bin="$1"
	[[ -x "$bin" && ! -d "$bin" ]] || return 1
	local raw
	raw="$("$bin" --version 2>/dev/null || true)"
	raw="${raw#v}"
	local major minor patch
	IFS='.' read -r major minor patch <<< "$raw"
	patch="${patch%%[^0-9]*}"
	[[ "$major" =~ ^[0-9]+$ && "$minor" =~ ^[0-9]+$ && "$patch" =~ ^[0-9]+$ ]] || return 1
	if (( major > MIN_NODE_MAJOR )); then return 0; fi
	if (( major < MIN_NODE_MAJOR )); then return 1; fi
	if (( minor > MIN_NODE_MINOR )); then return 0; fi
	if (( minor < MIN_NODE_MINOR )); then return 1; fi
	(( patch >= MIN_NODE_PATCH ))
}

ensure_node() {
	local candidates=()
	if [[ -n "${AMAZME_NODE:-}" ]]; then candidates+=("$AMAZME_NODE"); fi
	if [[ -n "${PI_ROAM_NODE:-}" ]]; then candidates+=("$PI_ROAM_NODE"); fi
	candidates+=(
		"/opt/homebrew/opt/node@26/bin/node"
		"/opt/homebrew/bin/node"
		"/usr/local/bin/node"
	)
	local from_path
	from_path="$(command -v node 2>/dev/null || true)"
	if [[ -n "$from_path" ]]; then candidates+=("$from_path"); fi

	NODE_BIN=""
	for candidate in "${candidates[@]}"; do
		if node_meets_minimum "$candidate"; then
			NODE_BIN="$candidate"
			break
		fi
	done

	if [[ -z "$NODE_BIN" ]]; then
		echo "error: AmazMe requires Node >= ${MIN_NODE_MAJOR}.${MIN_NODE_MINOR}.${MIN_NODE_PATCH}." >&2
		echo "Set AMAZME_NODE=/path/to/node or install Node >= ${MIN_NODE_MAJOR}.${MIN_NODE_MINOR}.${MIN_NODE_PATCH} (e.g. /opt/homebrew/bin/node)." >&2
		exit 1
	fi

	local node_dir
	node_dir="$(dirname "$NODE_BIN")"
	export PATH="${node_dir}:/opt/homebrew/bin:${PATH}"
	export AMAZME_NODE="$NODE_BIN"
	export PI_ROAM_NODE="$NODE_BIN"
}

run_roam() {
	"$NODE_BIN" --conditions=source --disable-warning=ExperimentalWarning "$ROAM_BIN" "$@"
}

build_mac_app() {
	echo "Building ${APP_NAME}.app..."
	(
		cd "$MAC_DIR"
		xcodebuild -scheme Pi -destination 'platform=macOS,arch=arm64' -derivedDataPath "$DERIVED_DATA" -quiet build
	)
}

cmd_gpui() {
	local action="${1:-run}"
	if (( $# > 1 )); then return 2; fi
	case "$action" in
		check|bench|build) "$ROOT_DIR/apps/gpui/pilot.sh" "$action"; return ;;
		run|--build) ;;
		*) echo "Usage: ./start.sh gpui [--build|build|check|bench]" >&2; return 2 ;;
	esac
	ensure_node
	if [[ "$AMAZME_PORT" == 8799 ]]; then
		echo "Port 8799 is reserved for Pi Roam." >&2
		return 2
	fi
	local app="$ROOT_DIR/apps/gpui/build/AmazMe GPUI.app"
	if [[ ! -d "$app" || "$action" == --build ]]; then
		"$ROOT_DIR/apps/gpui/pilot.sh" build
	fi
	if [[ -n "$AMAZME_PORT_SET" ]]; then
		run_roam start --port "$AMAZME_PORT" >/dev/null
	else
		run_roam start >/dev/null
	fi
	open "$app"
}

cmd_run() {
	local force_build=0
	for arg in "$@"; do
		case "$arg" in
			--build) force_build=1 ;;
			*)
				echo "error: unknown flag for run: $arg" >&2
				exit 2
				;;
		esac
	done

	ensure_node

	if (( force_build )) || [[ ! -d "$APP_BUNDLE" ]]; then
		build_mac_app
	fi

	if [[ -n "$AMAZME_PORT_SET" ]]; then
		echo "Starting AmazMe server on port ${AMAZME_PORT}..."
		run_roam start --port "$AMAZME_PORT"
	else
		echo "Starting AmazMe server (default port ${AMAZME_PORT})..."
		run_roam start
	fi

	echo "Launching ${APP_NAME}.app..."
	open -a "$APP_BUNDLE"
}

cmd_dev() {
	ensure_node
	echo "Starting AmazMe server in foreground on http://127.0.0.1:${AMAZME_PORT}..."
	exec "$NODE_BIN" --conditions=source --disable-warning=ExperimentalWarning "$ROAM_BIN" server --port "$AMAZME_PORT" "$@"
}

# Command printed by the native shell for a local instance in a source checkout.
cmd_server() {
	ensure_node
	local instance="default"
	if [[ "${1:-}" == "--pi" && $# -ge 2 ]]; then
		instance="$2"
		shift 2
	fi
	case "${1:-start}" in
		start|status|stop) [[ $# -le 1 ]] || return 2 ;;
		*) echo "Usage: ./start.sh server [--pi name] [start|status|stop]" >&2; return 2 ;;
	esac
	run_roam "${1:-start}" --pi "$instance"
}

cmd_build() {
	ensure_node
	echo "Building workspace packages and apps/roam..."
	(cd "$ROOT_DIR" && npm run build)
	build_mac_app
	echo "Built: $APP_BUNDLE"
}

cmd_check() {
	ensure_node
	(cd "$ROOT_DIR" && npm run check)
	(
		cd "$MAC_DIR"
		xcrun swift-format lint --strict --recursive --configuration .swift-format PiKit App UITests AppTests scripts
	)
}

cmd_test() {
	ensure_node
	(cd "$ROOT_DIR" && PI_ENV_DAEMON="" npm --prefix packages/env test -- test/paths.test.ts)
	(cd "$ROOT_DIR" && npm --prefix apps/roam test)
	(cd "$MAC_DIR" && ./scripts/test-pikit.sh)
}

cmd_stop() {
	ensure_node

	# Quit only AmazMe desktop apps that are actually running (never touch Pi Roam.app or launch a stopped app).
	local app_was_running=0
	for app_name in "AmazMe GPUI" "AmazMe Dev" "AmazMe"; do
		if pgrep -x "$app_name" >/dev/null 2>&1; then
			app_was_running=1
			osascript -e "tell application \"$app_name\" to quit" >/dev/null 2>&1 || true
		fi
	done
	if (( app_was_running )); then
		sleep 0.5
		pkill -x "AmazMe Dev" >/dev/null 2>&1 || true
		pkill -x "AmazMe" >/dev/null 2>&1 || true
	fi

	# Stop AmazMe's supervised background server via its own ~/Library/Application Support/AmazMe socket.
	run_roam stop >/dev/null 2>&1 || true

	# Clean up any lingering foreground AmazMe server processes owned by this checkout only.
	local pids
	pids="$(pgrep -f "$ROOT_DIR/apps/roam/src/(bin|supervisor|worker)\\.ts" 2>/dev/null || true)"
	if [[ -n "$pids" ]]; then
		echo "$pids" | xargs kill -TERM 2>/dev/null || true
		sleep 0.5
		pids="$(pgrep -f "$ROOT_DIR/apps/roam/src/(bin|supervisor|worker)\\.ts" 2>/dev/null || true)"
		if [[ -n "$pids" ]]; then
			echo "$pids" | xargs kill -KILL 2>/dev/null || true
		fi
	fi

	echo "AmazMe stopped."
}

cmd_status() {
	ensure_node
	echo "Node:    $NODE_BIN ($("$NODE_BIN" --version))"
	echo "App:     $APP_BUNDLE ($([[ -d "$APP_BUNDLE" ]] && echo "built" || echo "not built"))"
	if pgrep -x "AmazMe Dev" >/dev/null 2>&1; then
		echo "Desktop: AmazMe Dev running (pid $(pgrep -x "AmazMe Dev" | tr '\n' ' ' | sed 's/ $//'))"
	elif pgrep -x "AmazMe" >/dev/null 2>&1; then
		echo "Desktop: AmazMe running (pid $(pgrep -x "AmazMe" | tr '\n' ' ' | sed 's/ $//'))"
	else
		echo "Desktop: stopped"
	fi
	if pgrep -x "AmazMe GPUI" >/dev/null 2>&1; then echo "Pilot:   AmazMe GPUI running"; fi
	echo "Server:"
	run_roam status || true
	echo "Port ${AMAZME_PORT}:"
	lsof -nP -iTCP:"$AMAZME_PORT" -sTCP:LISTEN 2>/dev/null || echo "  (not listening)"
}

usage() {
	cat <<'EOF'
Usage: ./start.sh [command] [options]

Commands:
  run [--build]   Ensure Node >= 26.15.1, start AmazMe server (port 8899), build AmazMe Dev.app if missing (or --build), and launch it (default)
  gpui [--build|build|check|bench]  Run, build, verify or benchmark the independent macOS pilot
  server [--pi name] [start|status|stop]   Manage a single AmazMe server without opening the app
  dev             Run AmazMe server in the foreground on port 8899
  build           Build workspace packages, apps/roam, and AmazMe Dev.app
  check           Run Biome, TypeScript, machine-path checks, and swift-format strict lint
  test            Run packages/env paths tests, apps/roam tests, and PiKit Swift tests
  stop            Quit AmazMe Dev/AmazMe and stop only AmazMe-owned server processes (never touches Pi Roam / port 8799)
  status          Show Node version, desktop app status, AmazMe server status, and port 8899 listener
EOF
}

cmd="${1:-run}"
if (( $# > 0 )); then shift; fi

case "$cmd" in
	gpui) cmd_gpui "$@" ;;
	run) cmd_run "$@" ;;
	dev) cmd_dev "$@" ;;
	server) cmd_server "$@" ;;
	build) cmd_build "$@" ;;
	check) cmd_check "$@" ;;
	test) cmd_test "$@" ;;
	stop) cmd_stop "$@" ;;
	status) cmd_status "$@" ;;
	-h|--help|help) usage ;;
	*)
		echo "error: unknown command: $cmd" >&2
		usage >&2
		exit 2
		;;
esac
