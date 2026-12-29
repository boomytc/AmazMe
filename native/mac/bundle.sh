#!/bin/bash
# Assemble a local, ad-hoc signed macOS bundle with native Mach-O helpers.
set -euo pipefail
here="$(cd "$(dirname "$0")" && pwd -P)"
bin="$(cd "$1" && pwd -P)"
tmp="$(mktemp -d "$bin/.bundle.XXXXXXXX")"
trap 'rm -R -- "$tmp"' EXIT
app="$tmp/AmazMe.app"
code="$app/Contents/MacOS"
res="$app/Contents/Resources"
icons="$tmp/AmazMe.iconset"
mkdir -p "$code" "$res" "$icons"
plutil -lint "$here/Info.plist"
cp "$here/Info.plist" "$app/Contents/Info.plist"
cp "$here/../../LICENSE" "$res/LICENSE"
sips -s format png "$here/mark.svg" --out "$tmp/mark.png" >/dev/null
for size in 16 32 128 256 512; do
    for scale in 1 2; do
        suffix=""
        if [[ "$scale" == 2 ]]; then suffix="@2x"; fi
        sips -Z "$(( size * scale ))" "$tmp/mark.png" --out "$icons/icon_${size}x${size}${suffix}.png" >/dev/null
    done
done
iconutil -c icns "$icons" -o "$res/AmazMe.icns"
cp "$bin/desktop" "$code/AmazMe"
for name in ctl console service scan executor model maintenance; do
    cp "$bin/$name" "$code/$name"
    codesign --force --sign - --timestamp=none --identifier "app.amazingboom.amazme.blood.dev.$name" "$code/$name"
    codesign --verify --strict "$code/$name"
    if otool -L "$code/$name" | grep -Ei '/(WebKit|Electron|SwiftUI|AppKit)\.framework|libnode'; then
        echo "Unexpected UI or JS runtime in $name" >&2
        exit 1
    fi
done
codesign --force --sign - --timestamp=none "$app"
codesign --verify --strict --deep "$app"
# The previous verified bundle remains in place until the new one passes.
if [[ -e "$bin/AmazMe.app" ]]; then mv "$bin/AmazMe.app" "$tmp/previous.app"; fi
if ! mv "$app" "$bin/AmazMe.app"; then
    if [[ -d "$tmp/previous.app" ]]; then mv "$tmp/previous.app" "$bin/AmazMe.app"; fi
    exit 1
fi
printf 'AmazMe · %s/AmazMe.app\n' "$bin"
