#!/bin/bash
set -euo pipefail
cd "$(dirname "$0")"
app="$PWD/build/AmazMe GPUI.app"
contents="$app/Contents"
export CARGO_TARGET_DIR="$PWD/target"
cargo build --locked
mkdir -p "$contents"/{MacOS,Frameworks,Resources}
cp Info.plist "$contents/"
cp target/debug/amazme-gpui "$contents/MacOS/AmazMe GPUI"
cp target/debug/libAmazMeHost.dylib "$contents/Frameworks/"
cp bench/scene.html design.json "$contents/Resources/"
icon="../roam-mac/build/dd/Build/Products/Debug/AmazMe Dev.app/Contents/Resources/AppIconDev.icns"
if [[ -f "$icon" ]]; then cp "$icon" "$contents/Resources/"; fi
codesign -fs - "$contents/Frameworks/libAmazMeHost.dylib"
codesign -fs - "$app"
codesign --verify --deep --strict "$app"

# LaunchServices gives WebKit a key window. A background executable cannot
# exercise focus or requestAnimationFrame reliably.
run_fixture() {
    local result
    result="$(mktemp -d)"
    trap 'rm -rf "$result"' EXIT
    open -nFW "$app" --stdout "$result/out" --stderr "$result/err" --args "$@"
    if [[ ! -s "$result/out" ]]; then
        cat "$result/err" >&2
        echo "No result from $*. Keep the pilot window in the foreground." >&2
        exit 1
    fi
    cat "$result/out"
    rm -rf "$result"
    trap - EXIT
}
case "$1" in
    build) ;;
    check)
        cargo fmt --check
        cargo clippy --locked --all-targets -- -D warnings
        cargo test --locked
        xcrun swift-format lint --strict --configuration ../roam-mac/.swift-format host/*.swift bench/*.swift
        run_fixture --self-test --narrow | grep '^PASS '
        ;;
    bench)
        bench/control.sh
        for mode in light dark; do
            run_fixture --benchmark "$mode" | grep '"host":"GPUI"'
            run_fixture --benchmark "$mode" --narrow | grep '"host":"GPUI"'
        done
        ;;
    *) exit 2 ;;
esac
