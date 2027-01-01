#!/bin/bash
# Rebuild only the console and its transport, with an isolated database.
set -euo pipefail
umask 077
native="$(cd "$(dirname "$0")/.." && pwd -P)"
blood="${BLOOD:-$native/../.blood/toolchains/0.0.30/blood}"
if [[ ! -x "$blood" ]]; then blood="$(command -v blood || true)"; fi
[[ "$blood" = /* && -x "$blood" ]] || { echo 'Set BLOOD to the absolute path of Blood 0.0.30.' >&2; exit 2; }
tmp="$(mktemp -d /tmp/amazme-console-qa.XXXXXXXX)"
trap 'rm -rf -- "$tmp"' EXIT
cd "$tmp"
base="$(pwd -P)"
unset BLOOD_TOOLCHAIN BLOOD_PKG_ALLOW_LOCAL BLOOD_CACHE_DIR BLOOD_PKG_CACHE BLOOD_OBJ_CACHE BLOOD_STD_STORE
export HOME="$base/home" BLOOD_DB="$base/db" XDG_CACHE_HOME="$base/cache" TMPDIR="$base/tmp"
mkdir home cache tmp workspace
cd workspace
for name in agent am wire client console; do
    mkdir "$name"
    cp "$native/$name/"*.blood "$name/"
done
printf '%s\n' 'Workspace { toolchain:"0.0.30", members:["agent","am","wire","client","console"] }' > workspace.blood
"$blood" load .
"$blood" check --frozen
"$blood" lint console
"$blood" test console --guard
"$blood" build console.main -o "$base/console"
exec_test="$native/console/verify.py"
/usr/bin/python3 -B "$exec_test" "$base/console"
