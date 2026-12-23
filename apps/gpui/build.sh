#!/bin/bash
# GPUI hosts the local app's plugin page. Only the offline regression suite needs the native prototype.
set -euo pipefail
cd "$(dirname "$0")"
case "$1" in build|check) ;; *) exit 2 ;; esac
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked --bin amazme-desktop
mkdir -p build
stage="$(mktemp -d "$PWD/build/native.XXXXXX")"
trap 'rm -rf "$stage"' EXIT
bundle="AmazMe GPUI.app"
contents="$stage/$bundle/Contents"
mkdir -p "$contents"/{MacOS,Frameworks,Resources}
cp Info.plist "$contents/"
mkdir -p "$contents/MacOS" "$contents/Frameworks" "$contents/Resources/licenses"
cp ../../LICENSE "$contents/Resources/licenses/AmazMe"
cp target/debug/amazme-desktop "$contents/MacOS/AmazMe GPUI"
cp target/debug/libAmazMePage.dylib "$contents/Frameworks/"
xcrun actool --platform macosx --minimum-deployment-target 26.0 --target-device mac \
    --app-icon AppIconDev --output-partial-info-plist "$stage/icon.plist" \
    --compile "$contents/Resources" "$(cd ../roam-mac/App && pwd)/AppIconDev.icon" >/dev/null
codesign -fs - "$contents/Frameworks/libAmazMePage.dylib"
codesign -fs - "$stage/$bundle"
codesign --verify --deep --strict "$stage/$bundle"
if [[ "$1" == check ]]; then
    cargo fmt --check
    cargo clippy --locked --features native-probe --all-targets -- -D warnings
    cargo test --locked --features native-probe
    xcrun swift-format lint --strict --configuration ../roam-mac/.swift-format host/*.swift plugin/*.swift tests/*.swift
    xcrun swiftc -parse-as-library -swift-version 6 host/*.swift tests/Files.swift -o "$stage/files"
    "$stage/files"
    cargo build --locked --features native-probe --bin amazme-gpui
    probe="$stage/Native Probe.app"
    cp -R "$stage/$bundle" "$probe"
    cp target/debug/amazme-gpui "$probe/Contents/MacOS/AmazMe GPUI"
    cp target/debug/libAmazMeHost.dylib "$probe/Contents/Frameworks/"
    codesign -fs - "$probe/Contents/Frameworks/libAmazMeHost.dylib"
    codesign -fs - "$probe"
    for width in wide narrow; do
        args=(--self-test)
        if [[ "$width" == narrow ]]; then args+=(--narrow); fi
        open -nFW "$probe" --stdout "$stage/$width.out" --stderr "$stage/$width.err" --args "${args[@]}"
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
