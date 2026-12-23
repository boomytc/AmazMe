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
cp target/debug/amazme-gpui "$contents/MacOS/AmazMe GPUI"
cp target/debug/libAmazMeHost.dylib "$contents/Frameworks/"
xcrun actool --platform macosx --minimum-deployment-target 26.0 --target-device mac \
    --app-icon AppIconDev --output-partial-info-plist "$stage/icon.plist" \
    --compile "$contents/Resources" "$(cd ../roam-mac/App && pwd)/AppIconDev.icon" >/dev/null
codesign -fs - "$contents/Frameworks/libAmazMeHost.dylib"
codesign -fs - "$stage/$bundle"
codesign --verify --deep --strict "$stage/$bundle"
if [[ -d "build/$bundle" ]]; then mv "build/$bundle" "$stage/previous.app"; fi
if ! mv "$stage/$bundle" "build/$bundle"; then
    if [[ -d "$stage/previous.app" ]]; then mv "$stage/previous.app" "build/$bundle"; fi
    exit 1
fi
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
        open -nFW "$PWD/build/$bundle" --stdout "$stage/$width.out" --stderr "$stage/$width.err" --args "${args[@]}"
        if ! grep '^PASS ' "$stage/$width.out"; then
            cat "$stage/$width.err" >&2
            exit 1
        fi
    done
fi
