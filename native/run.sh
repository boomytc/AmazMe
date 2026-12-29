#!/bin/bash
# Development entry point. No shell or script remains in the service process.
set -euo pipefail
umask 077
here="$(cd "$(dirname "$0")" && pwd -P)"
root="$(cd "$here/.." && pwd -P)"
bin="$here/build"
offline="${BLOOD_OFFLINE:-0}"
stage=""

fail() { printf 'AmazMe: %s\n' "$*" >&2; exit 2; }
usage() {
    cat <<'USAGE'
./start.sh native dev [--folder /path | --session ID] [--dark]
./start.sh native start | status | stop
./start.sh native ctl help
./start.sh native check | build | test [--offline] [--window]
AMAZME_NATIVE_INSTANCE selects a local profile (default dev).
AMAZME_NATIVE_HOME overrides its private directory for an isolated instance.
Set BLOOD to the pinned compiler executable when building from source.
USAGE
}

prepare() {
    local version candidate compiler actual
    version="$(awk -F'"' '/^[[:space:]]*toolchain:/ {print $2}' "$here/workspace.blood")"
    [[ -n "$version" ]] || fail 'missing workspace toolchain'
    unset BLOOD_TOOLCHAIN BLOOD_STD_STORE BLOOD_OBJ_CACHE BLOOD_PKG_CACHE BLOOD_PKG_ALLOW_LOCAL
    if [[ -n "${BLOOD:-}" ]]; then
        compiler="$(command -v "$BLOOD")" || fail "cannot find BLOOD ($version required)"
    else
        compiler=""
        for candidate in "$root/.blood/toolchains/$version/blood" "$HOME/.local/share/blood-toolchains/$version/blood" "$(command -v blood || true)"; do
            if [[ -x "$candidate" && ! -d "$candidate" ]]; then compiler="$candidate"; break; fi
        done
    fi
    [[ -n "$compiler" ]] || fail "set BLOOD to the Blood $version executable"
    case "$compiler" in /*) ;; *) compiler="$PWD/$compiler" ;; esac
    actual="$("$compiler" --version)" || fail "cannot run Blood $version"
    [[ "$actual " == "blood $version "* ]] || fail "Blood $version required, found $actual"
    echo "$actual" >&2
    blood="$compiler"
    local cache="${XDG_CACHE_HOME:-$HOME/Library/Caches}/AmazMe/native/blood-$version"
    mkdir -p "$cache"
    export BLOOD_DB="$cache/store-$(stat -f '%d-%i' "$here")" BLOOD_CACHE_DIR="$cache/deps"
    export BLOOD_JOBS="${BLOOD_JOBS:-3}" BLOOD_THREADS="${BLOOD_THREADS:-3}"
    export GIT_TERMINAL_PROMPT=0
    cd "$here"
    if [[ "$offline" == 1 ]]; then
        "$blood" pkg fetch --offline --frozen
    else
        "$blood" pkg fetch
    fi
    "$blood" load .
}

build_all() {
    local target
    mkdir -p "$bin"
    stage="$(mktemp -d "$bin/.build.XXXXXXXX")"
    trap '[[ -z "$stage" ]] || rm -R -- "$stage"' EXIT
    for target in scan service ctl desktop; do
        "$blood" build "$target.main" --offline --frozen -o "$stage/$target"
    done
    # A failed compilation leaves the running generation untouched.
    for target in scan service ctl desktop; do mv -f "$stage/$target" "$bin/$target"; done
    rmdir "$stage"
    stage=""
    touch "$bin/.built"
}

fresh() {
    local target changed
    [[ -f "$bin/.built" ]] || return 1
    for target in scan service ctl desktop; do [[ -x "$bin/$target" ]] || return 1; done
    changed="$(find "$here" -type f \( -name '*.blood' -o -name package.lock \) -newer "$bin/.built" -print -quit)"
    [[ -z "$changed" ]]
}

instance() {
    local key="${AMAZME_NATIVE_INSTANCE:-dev}" data marker
    [[ "$key" =~ ^[a-zA-Z0-9][a-zA-Z0-9_-]{0,47}$ ]] || fail 'invalid instance name'
    data="${AMAZME_NATIVE_HOME:-$HOME/Library/Application Support/AmazMe/native/v1/$key}"
    [[ "$data" == /* && "$data" != / && ! -L "$data" ]] || fail 'use an absolute private data directory'
    case "$data/" in
        "$HOME/.config/pi/"*|"$HOME/Library/Application Support/Pi/"*|"$HOME/Library/Caches/Pi/"*|"$HOME/Library/Logs/Pi/"*)
            fail 'refusing a Pi directory' ;;
    esac
    if [[ "$action" == start || "$action" == dev ]]; then
        mkdir -p "$data"
    elif [[ ! -d "$data" ]]; then
        echo 'AmazMe: native service is offline' >&2
        exit 3
    fi
    data="$(cd "$data" && pwd -P)"
    [[ "$data" != / && -O "$data" && "$(stat -f '%Lp' "$data")" == 700 ]] || fail 'profile must belong to you and have mode 0700'
    marker="$data/.amazme-native-v1"
    if [[ ! -f "$marker" || -L "$marker" ]]; then
        [[ "$action" == start || "$action" == dev ]] || fail 'unrecognized instance'
        [[ -z "$(find "$data" -mindepth 1 -maxdepth 1 -print -quit)" || ( -f "$marker" && ! -L "$marker" ) ]] || fail 'choose an empty private directory for a new instance'
        (set -C; : > "$marker") 2>/dev/null || [[ -f "$marker" && ! -L "$marker" ]] || fail 'cannot initialize profile'
    fi
    export AMAZME_NATIVE_HOME="$data"
}

action="${1:-dev}"
if (( $# )); then shift; fi
case "$action" in
    help|--help|-h) usage ;;
    build|check|test)
        window=0
        for arg in "$@"; do
            case "$arg" in
                --offline) offline=1 ;;
                --window) [[ "$action" == test ]] || fail '--window is for test'; window=1 ;;
                *) fail "unknown option $arg" ;;
            esac
        done
        prepare
        if [[ "$action" == check ]]; then
            "$blood" check --frozen --offline
            "$blood" lint --frozen
        else
            if [[ "$action" == test ]]; then "$blood" test --guard --frozen; fi
            build_all
            if [[ "$action" == test ]]; then
                /usr/bin/python3 -B qa/service_test.py "$bin"
                if [[ "$window" == 1 ]]; then /usr/bin/python3 -B qa/desktop_test.py "$bin"; fi
            fi
        fi
        ;;
    start|dev|status|stop|ctl)
        if [[ "$action" != dev && "$action" != ctl && $# -gt 0 ]]; then fail 'unexpected argument'; fi
        if [[ "$action" == dev || "$action" == start ]]; then
            if ! fresh; then (prepare; build_all) >&2; fi
        fi
        [[ -x "$bin/ctl" ]] || fail 'run ./start.sh native build first'
        if [[ "$action" == ctl && "${1:-help}" == help ]]; then exec "$bin/ctl" help; fi
        instance
        case "$action" in
            start) exec "$bin/ctl" start ;;
            dev)
                "$bin/ctl" start >&2
                exec "$bin/desktop" "$@"
                ;;
            status) exec "$bin/ctl" status ;;
            stop) exec "$bin/ctl" shutdown ;;
            ctl) exec "$bin/ctl" "$@" ;;
        esac
        ;;
    *) usage >&2; exit 2 ;;
esac
