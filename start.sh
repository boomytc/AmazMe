#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cd "$ROOT_DIR"

usage() {
  cat <<'EOF'
Usage: ./start.sh [command] [args...]

Commands:
  (default)        Build and launch AmazMe desktop cockpit (debug)
  --release        Build and launch AmazMe desktop cockpit (release)
  ctl [args...]    Run amazme-ctl (e.g. ./start.sh ctl discover --json)
  check            Run cargo fmt --check and strict clippy (-D warnings)
  test             Run full workspace test suite
  build [--release] Build all workspace binaries
  -h, --help       Show this help message
EOF
}

cmd="${1:-run}"

case "$cmd" in
  run)
    exec cargo run -p amazme-app --bin amazme
    ;;
  --release)
    exec cargo run --release -p amazme-app --bin amazme
    ;;
  ctl)
    shift
    exec cargo run -q -p amazme-cli --bin amazme-ctl -- "$@"
    ;;
  check)
    cargo fmt --all --check
    cargo clippy --workspace --all-targets -- -D warnings
    ;;
  test)
    cargo test --workspace
    ;;
  build)
    shift
    if [[ "${1:-}" == "--release" ]]; then
      cargo build --release --workspace
    else
      cargo build --workspace
    fi
    ;;
  -h|--help)
    usage
    ;;
  *)
    echo "Unknown command: $cmd" >&2
    usage >&2
    exit 1
    ;;
esac
