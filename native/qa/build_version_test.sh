#!/bin/bash
set -euo pipefail
script="$(dirname "$0")/../mac/build_version.sh"
tmp="$(mktemp -d)"
trap 'rm -rf -- "$tmp"' EXIT
export HOME="$tmp"
unset AMAZME_VERSION
day="$(TZ=Asia/Shanghai date '+%y.%m%d')"
reserve() { /bin/bash "$script" "$tmp"; }
[[ "$(reserve)" == "$day.1" ]]
plist="$tmp/AmazMe.app/Contents/Info.plist"
mkdir -p "$(dirname "$plist")"
plutil -create xml1 "$plist"
plutil -insert CFBundleVersion -string "$day.4" "$plist"
[[ "$(reserve)" == "$day.5" ]]
rm "$plist"
[[ "$(AMAZME_VERSION="$day.8" reserve)" == "$day.8" ]]
for invalid in "$day.8" "$day.7" "$day.01" "invalid"; do
    if AMAZME_VERSION="$invalid" reserve 2>/dev/null; then exit 1; fi
done
for i in {1..8}; do reserve > "$tmp/out-$i" & done
wait
for i in {9..16}; do grep -qxF "$day.$i" "$tmp"/out-*; done
echo 'ok: build version migration, overrides and concurrent reservations'
