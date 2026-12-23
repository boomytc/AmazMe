#!/bin/bash
# Build the native workspace without the SwiftUI binary, its assets or WebKit.
set -euo pipefail
cd "$(dirname "$0")"
case "$1" in build|check) ;; *) exit 2 ;; esac
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked
mkdir -p build
stage="$(mktemp -d "$PWD/build/native.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
bundle="AmazMe GPUI.app"
contents="$stage/$bundle/Contents"
mkdir -p "$contents"/{MacOS,Frameworks,Resources}
cp Info.plist "$contents/"
# The signed app must run against its own protocol version, even if the checkout changes.
resources="$contents/Resources"
ghostty="plugins/terminals/vendor/ghostty"
mkdir -p "$resources/scripts" "$resources/$ghostty" "$resources/licenses"
cp "../roam/$ghostty"/{ghostty-vt.wasm,LICENSE} "$resources/$ghostty/"
cp ../../LICENSE "$resources/licenses/AmazMe"
for package in @codemirror/state @marijn/find-cluster-break articulated partial-json sparse-array-rled; do
    cp "../../node_modules/$package/LICENSE" "$resources/licenses/${package##*/}"
done
../../node_modules/.bin/esbuild ../roam/scripts/desktop.ts --bundle --platform=node --format=esm \
    --conditions=source --target=node26 --log-level=warning --legal-comments=eof \
    --banner:js='import {createRequire as makeRequire} from "node:module"; const require=makeRequire(import.meta.url);' \
    --outfile="$resources/scripts/desktop.mjs"
"${AMAZME_NODE:-node}" --check "$resources/scripts/desktop.mjs"
cp target/debug/amazme-gpui "$contents/MacOS/AmazMe GPUI"
cp target/debug/libAmazMeHost.dylib "$contents/Frameworks/"
xcrun actool --platform macosx --minimum-deployment-target 26.0 --target-device mac \
    --app-icon AppIconDev --output-partial-info-plist "$stage/icon.plist" \
    --compile "$contents/Resources" "$(cd ../roam-mac/App && pwd)/AppIconDev.icon" >/dev/null
codesign -fs - "$contents/Frameworks/libAmazMeHost.dylib"
codesign -fs - "$stage/$bundle"
codesign --verify --deep --strict "$stage/$bundle"
if [[ "$1" == check ]]; then
    cargo fmt --check
    cargo clippy --locked --all-targets -- -D warnings
    cargo test --locked
    xcrun swift-format lint --strict --configuration ../roam-mac/.swift-format host/*.swift tests/*.swift
    xcrun swiftc -parse-as-library -swift-version 6 host/*.swift tests/Files.swift -o "$stage/files"
    "$stage/files"
    for width in wide narrow; do
        args=(--self-test)
        if [[ "$width" == narrow ]]; then args+=(--narrow); fi
        open -nFW "$stage/$bundle" --stdout "$stage/$width.out" --stderr "$stage/$width.err" --args "${args[@]}"
        if ! grep '^PASS ' "$stage/$width.out"; then
            cat "$stage/$width.err" >&2
            exit 1
        fi
    done
fi
if [[ -d "build/$bundle" ]]; then mv "build/$bundle" "$stage/previous.app"; fi
if ! mv "$stage/$bundle" "build/$bundle"; then
    if [[ -d "$stage/previous.app" ]]; then mv "$stage/previous.app" "build/$bundle"; fi
    exit 1
fi
