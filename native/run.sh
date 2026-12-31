#!/bin/bash
# Development entry point. No shell or script remains in the service process.
set -euo pipefail
umask 077
here="$(cd "$(dirname "$0")" && pwd -P)"
root="$(cd "$here/.." && pwd -P)"
bin="$here/build"
offline="${BLOOD_OFFLINE:-0}"
stage=""
products=(scan executor runner gateway model service ctl console maintenance desktop terminal)

fail() { printf 'AmazMe: %s\n' "$*" >&2; exit 2; }
usage() {
    cat <<'USAGE'
./start.sh dev [--check] [--folder /path | --session ID] [--dark]
./start.sh start | status | stop
./start.sh agent help | auth
./start.sh chat [--folder /path | --session ID]
./start.sh ctl help
./start.sh doctor | backup /new/archive | verify /archive | restore /archive /new/profile
./start.sh check | build | test [--offline] [--window]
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
    for target in "${products[@]}"; do
        "$blood" build "$target.main" --offline --frozen -o "$stage/$target"
    done
    /usr/bin/swiftc -O -target arm64-apple-macosx14.0 "$here/mac/voice_bridge.swift" -o "$stage/amazme-voice"
    /usr/bin/swiftc -O -target arm64-apple-macosx14.0 "$here/mac/desktop_bridge.swift" -o "$stage/amazme-ax"
    # A failed compilation leaves the running generation untouched.
    for target in "${products[@]}" amazme-voice amazme-ax; do mv -f "$stage/$target" "$bin/$target"; done
    rmdir "$stage"
    stage=""
    touch "$bin/.built"
}

fresh() {
    local target changed
    [[ -f "$bin/.built" ]] || return 1
    for target in "${products[@]}" amazme-voice amazme-ax; do [[ -x "$bin/$target" ]] || return 1; done
    changed="$(find "$here" -path "$bin" -prune -o -type f \( -name '*.blood' -o -name package.lock -o -name '*.c' -o -name '*.m' -o -name '*.h' -o -name '*.swift' \) -newer "$bin/.built" -print -quit)"
    [[ -z "$changed" ]]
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
            if [[ "$action" == test ]]; then
                if [[ "$offline" == 1 ]]; then
                    "$blood" test --guard --frozen --offline
                else
                    "$blood" test --guard --frozen
                fi
            fi
            build_all
            if [[ "$action" == build ]]; then
                BLOOD_OFFLINE="$offline" "$here/mac/bundle.sh" "$bin"
                /usr/bin/python3 -B qa/bundle_test.py --static "$bin/AmazMe.app"
            fi
            if [[ "$action" == test ]]; then
                /bin/bash qa/build_version_test.sh
                /usr/bin/python3 -B qa/service_test.py "$bin"
                /usr/bin/python3 -B qa/profile_test.py "$bin"
                /usr/bin/python3 -B qa/browse_test.py "$bin"
                /usr/bin/python3 -B qa/timeline_test.py "$bin"
                /usr/bin/python3 -B qa/resources_test.py "$bin"
                /usr/bin/python3 -B qa/author_test.py "$bin"
                /usr/bin/python3 -B qa/revise_test.py "$bin"
                /usr/bin/python3 -B qa/policy_goal_test.py "$bin"
                /usr/bin/python3 -B qa/rewind_test.py "$bin"
                /usr/bin/python3 -B qa/runner_test.py "$bin"
                /usr/bin/python3 -B qa/swarm_test.py "$bin"
                /usr/bin/python3 -B qa/m13_automation_test.py "$bin"
                /usr/bin/python3 -B qa/voice_bridge_test.py "$bin"
                /usr/bin/python3 -B qa/ax_bridge_test.py "$bin"
                /usr/bin/python3 -B qa/gateway_test.py "$bin"
                /usr/bin/python3 -B qa/m15_e2e_test.py "$bin"
                /usr/bin/python3 -B qa/plugins_e2e_test.py "$bin"
                BLOOD="$blood" BLOOD_OFFLINE="$offline" /usr/bin/python3 -B qa/plugin_ui_test.py "$bin"
                if [[ -d "$bin/AmazMe.app" ]]; then
                    /usr/bin/python3 -B qa/bundle_test.py --static "$bin/AmazMe.app"
                fi
                /usr/bin/python3 -B qa/fault_recovery_test.py "$bin"
                BLOOD="$blood" /usr/bin/python3 -B qa/transport_test.py
                BLOOD="$blood" /usr/bin/python3 -B qa/providers_test.py
                BLOOD="$blood" /usr/bin/python3 -B qa/local_model_test.py
                /usr/bin/python3 -B maintenance/verify.py "$bin"
                BLOOD="$blood" "$here/mcp/verify.sh"
                /usr/bin/python3 -B console/verify.py "$bin/console"
                if [[ "$window" == 1 ]]; then
                    /usr/bin/python3 -B qa/desktop_test.py "$bin"
                    /usr/bin/python3 -B qa/mention_test.py "$bin" --window
                    /usr/bin/python3 -B qa/terminal_test.py "$bin"
                    /usr/bin/python3 -B qa/file_window_test.py "$bin"
                    BLOOD="$blood" /usr/bin/python3 -B qa/offline.py "$bin"
                else
                    /usr/bin/python3 -B qa/mention_test.py "$bin"
                fi
            fi
        fi
        ;;
    doctor|backup|verify|restore)
        case "$action:$#" in
            doctor:0|backup:1|verify:1|restore:2) ;;
            *) fail 'check maintenance arguments with ./start.sh help' ;;
        esac
        if ! fresh; then (prepare; build_all) >&2; fi
        exec "$bin/maintenance" "$action" "$@"
        ;;
    auth)
        [[ $# == 0 ]] || fail 'do not pass keys as arguments'
        if ! fresh; then (prepare; build_all) >&2; fi
        if [[ -t 0 ]]; then
            IFS= read -r -s -p 'DeepSeek API key: ' secret
            printf '\n' >&2
            printf '%s' "$secret" | "$bin/ctl" auth
            unset secret
        else
            exec "$bin/ctl" auth
        fi
        ;;
    start|dev|status|stop|ctl|agent|chat)
        if [[ "$action" != dev && "$action" != ctl && "$action" != agent && "$action" != chat && $# -gt 0 ]]; then fail 'unexpected argument'; fi
        if [[ "$action" == dev || "$action" == start || "$action" == agent || "$action" == chat ]]; then
            if ! fresh; then (prepare; build_all) >&2; fi
        fi
        [[ -x "$bin/ctl" ]] || fail 'run ./start.sh build first'
        if [[ "$action" == ctl && "${1:-help}" == help ]]; then exec "$bin/ctl" help; fi
        if [[ "$action" == agent && "${1:-help}" == help ]]; then exec "$bin/ctl" agent help; fi
        if [[ "$action" == chat && ( "${1:-}" == -h || "${1:-}" == --help ) ]]; then exec "$bin/console" --help; fi
        case "$action" in
            start) exec "$bin/ctl" start ;;
            agent|chat)
                if ! answer="$("$bin/ctl" start)"; then printf '%s\n' "$answer" >&2; exit 1; fi
                if [[ "$action" == chat ]]; then exec "$bin/console" "$@"; fi
                exec "$bin/ctl" agent "$@"
                ;;
            dev) exec "$bin/desktop" "$@" ;;
            status) exec "$bin/ctl" status ;;
            stop) exec "$bin/ctl" shutdown ;;
            ctl) exec "$bin/ctl" "$@" ;;
        esac
        ;;
    *) usage >&2; exit 2 ;;
esac
