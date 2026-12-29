#!/bin/bash
# Native design checks. No app, model credential or persistent user profile is used.
set -euo pipefail
unset BLOOD_TOOLCHAIN BLOOD_PKG_ALLOW_LOCAL
here="$(cd "$(dirname "$0")" && pwd)"
compiler="$(command -v "${BLOOD:-blood}")" || { echo "Set BLOOD to the compiler path." >&2; exit 2; }
case "$compiler" in /*) ;; *) compiler="$PWD/$compiler" ;; esac
version="$(awk -F'"' '/^ +toolchain:/ {print $2}' "$here/package.blood")"
actual="$("$compiler" --version)"
[[ "$actual " == "blood $version "* ]] || { echo "Blood $version required." >&2; exit 2; }

umask 077
scratch="$(mktemp -d "${TMPDIR:-/tmp}/amazme-checks.XXXXXXXX")"
scratch="$(cd "$scratch" && pwd -P)"
child=""
cleanup() {
    if [[ -n "$child" ]]; then
        kill -KILL "$child" 2>/dev/null || true
        wait "$child" 2>/dev/null || true
    fi
    cd "$here"
    rm -R -- "$scratch"
}
trap cleanup EXIT
trap 'exit 1' INT TERM HUP
export BLOOD_DB="$scratch/store"
export HOME="$scratch/home" XDG_CACHE_HOME="$scratch/cache" TMPDIR="$scratch/tmp"
unset BLOOD_PKG_CACHE
mkdir -p "$HOME" "$XDG_CACHE_HOME" "$TMPDIR"
export BLOOD_JOBS="${BLOOD_JOBS:-3}" BLOOD_THREADS="${BLOOD_THREADS:-3}"
cd "$here"
"$compiler" pkg fetch
"$compiler" load .
"$compiler" check --frozen
"$compiler" lint --frozen
"$compiler" test --frozen --guard
probe="$scratch/probe"
"$compiler" build --frozen -o "$probe"

# Make failed comparisons fatal even on older Bash versions where errexit
# alone does not reliably stop on [[ ... ]] inside functions.
expect_equal() {
    if [[ "$1" != "$2" ]]; then
        printf 'Expected %q, got %q\n' "$2" "$1" >&2
        exit 1
    fi
}

check_boundary() {
    local phase="$1" expected="$2" marker="$3" iteration="$4"
    local folder="$scratch/$phase-$iteration" message status=0 line result
    echo "Checking $phase ($iteration/8)"
    mkdir "$folder"
    cd "$folder"
    : > .isolated-probe
    "$probe" init
    mkfifo gate results
    # Keep stdin open, so the child remains inside the selected crash window.
    exec 3<>gate 4<>results
    "$probe" "$phase" <&3 >&4 &
    child=$!
    for line in wal 2 1 1 "barrier $phase"; do
        read -r -t 15 -u 4 message || { echo "No child response at $phase" >&2; exit 1; }
        expect_equal "$message" "$line"
    done
    kill -KILL "$child"
    wait "$child" 2>/dev/null || status=$?
    child=""
    exec 3>&- 4>&-
    expect_equal "$status" 137
    result="$("$probe" inspect)"
    expect_equal "$result" "$expected"
    if [[ "$marker" == yes ]]; then
        expect_equal "$(cat marker)" first
        echo "later user edit" > marker
    else
        [[ ! -e marker ]] || { echo "Unexpected file at $phase" >&2; exit 1; }
    fi
    if [[ "$phase" != before ]]; then
        result="$("$probe" repeat)"
        expect_equal "$result" duplicate
        result="$("$probe" inspect)"
        expect_equal "$result" "$expected"
        if [[ "$marker" == yes ]]; then
            expect_equal "$(cat marker)" "later user edit"
        else
            [[ ! -e marker ]] || { echo "Duplicate wrote a file at $phase" >&2; exit 1; }
        fi
    fi
    result="$(sqlite3 -batch -init /dev/null test.db 'PRAGMA integrity_check; PRAGMA foreign_key_check;')"
    expect_equal "$result" ok
}

requested=$'1\n1\t1\trequested'
started="$requested"$'\n2\t1\tstarted'
done="$started"$'\n3\t1\tdone'
for round in {1..8}; do
    check_boundary before   '0'                              no  "$round"
    check_boundary prepared "$requested"$'\n1\t1\tprepared' no  "$round"
    check_boundary started  "$started"$'\n1\t1\tstarted'    no  "$round"
    check_boundary wrote    "$started"$'\n1\t1\tstarted'    yes "$round"
    check_boundary done     "$done"$'\n1\t1\tdone'           yes "$round"
    echo "Crash and recovery checks: $round/8"
done
