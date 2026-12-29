#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "$0")" && pwd)"
if [[ "${1:-}" == native ]]; then
	shift
	exec "$ROOT_DIR/native/run.sh" "$@"
fi

ROAM_BIN="$ROOT_DIR/apps/roam/src/bin.ts"
DESKTOP="$ROOT_DIR/apps/electron"
APP_NAME="AmazMe Dev"
APP_BUNDLE="$DESKTOP/build/$APP_NAME.app"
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

build_desktop() {
	npm --prefix "$DESKTOP" run build
}

product_version() {
	"$NODE_BIN" "$DESKTOP/version.mjs"
}

bundle_version() {
	local version
	if version="$(plutil -extract CFBundleShortVersionString raw "$APP_BUNDLE/Contents/Info.plist" 2>/dev/null)"; then
		echo "$version"
	else
		echo "not built"
	fi
}

check_port() {
	if [[ ! "$AMAZME_PORT" =~ ^[1-9][0-9]{0,4}$ ]] || (( AMAZME_PORT > 65535 || AMAZME_PORT == 8799 )); then
		echo "Invalid AmazMe port. Port 8799 belongs to Pi Roam." >&2
		exit 2
	fi
}

cmd_run() {
	check_port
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

	local version
	version="$(product_version)"
	if (( force_build )) || [[ "$(bundle_version)" != "$version" ]]; then
		build_desktop
	fi

	echo "Starting AmazMe $version server on port ${AMAZME_PORT}..."
	cmd_server start >/dev/null

	echo "Launching ${APP_NAME}.app..."
	open --env "AMAZME_NODE=$NODE_BIN" --env "AMAZME_PORT=$AMAZME_PORT" "$APP_BUNDLE"
}

cmd_dev() {
	check_port
	for arg in "$@"; do
		case "$arg" in --port|--port=*) echo "Set AMAZME_PORT to change the port." >&2; return 2 ;; esac
	done
	ensure_node
	local version
	version="$(product_version)"
	echo "Starting AmazMe $version server in foreground on http://127.0.0.1:${AMAZME_PORT}..."
	exec "$NODE_BIN" --conditions=source --disable-warning=ExperimentalWarning "$ROAM_BIN" server --port "$AMAZME_PORT" "$@"
}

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
	if [[ "${1:-start}" == start && "$instance" == default && -n "$AMAZME_PORT_SET" ]]; then
		check_port
		run_roam start --pi "$instance" --port "$AMAZME_PORT"
	else
		run_roam "${1:-start}" --pi "$instance"
	fi
}

cmd_build() {
	ensure_node
	echo "Building workspace packages and apps/roam..."
	(cd "$ROOT_DIR" && npm run build)
	build_desktop
	echo "Built: $APP_BUNDLE"
}

cmd_check() {
	ensure_node
	(cd "$ROOT_DIR" && npm run check)
}

cmd_test() {
	ensure_node
	(cd "$ROOT_DIR" && PI_ENV_DAEMON="" npm --prefix packages/env test -- test/paths.test.ts)
	(cd "$ROOT_DIR" && npm --prefix apps/roam test)
	npm --prefix "$DESKTOP" test
}

cmd_stop() {
	ensure_node

	# Match the actual checkout executable, never another Electron application.
	for name in "$APP_NAME" "AmazMe"; do
		while IFS= read -r pid; do
			if [[ "$(ps -p "$pid" -o comm=)" == "$DESKTOP/build/$name.app/Contents/MacOS/$name" ]]; then
				kill -TERM "$pid" || true
			fi
		done < <(pgrep -x "$name" || true)
	done

	# Stop AmazMe's supervised background server via its own ~/Library/Application Support/AmazMe socket.
	run_roam stop >/dev/null 2>&1 || true

	echo "AmazMe stopped."
}

cmd_status() {
	ensure_node
	local version
	version="$(product_version)"
	echo "AmazMe:  $version"
	echo "Node:    $NODE_BIN ($("$NODE_BIN" --version))"
	echo "App:     $APP_BUNDLE ($(bundle_version))"
	local app_name pids running=0
	for app_name in "$APP_NAME" "AmazMe"; do
		if pids="$(pgrep -x "$app_name")"; then
			echo "Desktop: $app_name running (pid ${pids//$'\n'/ })"
			running=1
		fi
	done
	if (( ! running )); then echo "Desktop: stopped"; fi
	echo "Server:"
	run_roam status || true
	echo "Port ${AMAZME_PORT}:"
	lsof -nP -iTCP:"$AMAZME_PORT" -sTCP:LISTEN 2>/dev/null || echo "  (not listening)"
}

usage() {
	cat <<'EOF'
Usage: ./start.sh [command] [options]

Commands:
  native [dev|start|status|stop|ctl|build|check|test]   Native Blood workbench (independent of Node)
  run [--build]   Build if missing, version changed or --build, start AmazMe server (port 8899) and launch the app (default)
  version         Check and print the prepared AmazMe version offline
  prepare-version Prepare a candidate from published tags on origin
  server [--pi name] [start|status|stop]   Manage a single AmazMe server without opening the app
  dev             Run AmazMe server in the foreground on port 8899
  build           Build workspace packages, apps/roam, and AmazMe Dev.app
  check           Run Biome, TypeScript, machine-path checks, and desktop checks
  test            Run packages/env paths tests, apps/roam tests, and Electron tests
  stop            Quit AmazMe Dev/AmazMe and stop only AmazMe-owned server processes (never touches Pi Roam / port 8799)
  status          Show Node version, desktop app status, AmazMe server status, and port 8899 listener
EOF
}

cmd="${1:-run}"
if (( $# > 0 )); then shift; fi

case "$cmd" in
	version|--version) ensure_node; product_version ;;
	prepare-version) ensure_node; "$NODE_BIN" "$DESKTOP/prepare-version.mjs" ;;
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
