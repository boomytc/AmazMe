#!/bin/bash
# Assemble a signed macOS arm64 bundle with native Mach-O helpers.
# Supports Beijing-time YY.MMDD.R versioning, Developer ID + Hardened Runtime
# signing (AMAZME_CODESIGN_ID), and Notarization (AMAZME_NOTARY_PROFILE),
# falling back cleanly to local ad-hoc signing when no Developer ID is set.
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
plutil -lint "$here/entitlements.plist"
cp "$here/Info.plist" "$app/Contents/Info.plist"

# Beijing time (Asia/Shanghai) YY.MMDD.R release version convention.
release_ver="${AMAZME_VERSION:-$(TZ=Asia/Shanghai date '+%y.%m%d').1}"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $release_ver" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $release_ver" "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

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

sign_id="${AMAZME_CODESIGN_ID:--}"
sign_opts=(--force --sign "$sign_id")
if [[ "$sign_id" == "-" ]]; then
    sign_opts+=(--timestamp=none)
else
    sign_opts+=(--options runtime --timestamp --entitlements "$here/entitlements.plist")
fi

cp "$bin/desktop" "$code/AmazMe"
for name in ctl console service scan executor runner gateway model maintenance terminal amazme-voice amazme-ax; do
    cp "$bin/$name" "$code/$name"
    codesign "${sign_opts[@]}" --identifier "app.amazingboom.amazme.blood.dev.$name" "$code/$name"
    codesign --verify --strict "$code/$name"
    forbidden='/(WebKit|Electron|SwiftUI|AppKit)\.framework|libnode'
    if [[ "$name" == terminal ]]; then forbidden='/(WebKit|Electron|SwiftUI)\.framework|libnode'; fi
    if otool -L "$code/$name" | grep -Ei "$forbidden"; then
        echo "Unexpected UI or JS runtime in $name" >&2
        exit 1
    fi
done
chmod -R u+rwX,go+rX,go-w "$app"
codesign "${sign_opts[@]}" "$app"
codesign --verify --strict --deep "$app"

# Archive only the newly signed bundle. A fresh extraction must run from
# system libraries alone. The development toolchain and profiles stay out.
archive="AmazMe-macOS-arm64.zip"
unpacked="$tmp/unpacked"
mkdir -p "$unpacked"
/usr/bin/ditto -c -k --sequesterRsrc --keepParent "$app" "$tmp/$archive"

if [[ -n "${AMAZME_NOTARY_PROFILE:-}" && "$sign_id" != "-" ]]; then
    xcrun notarytool submit "$tmp/$archive" --keychain-profile "$AMAZME_NOTARY_PROFILE" --wait
    xcrun stapler staple "$app"
    /usr/bin/ditto -c -k --sequesterRsrc --keepParent "$app" "$tmp/$archive"
fi

/usr/bin/ditto -x -k "$tmp/$archive" "$unpacked"
copy="$unpacked/AmazMe.app"
codesign --verify --strict --deep "$copy"
for binary in "$copy/Contents/MacOS/"*; do
    [[ -x "$binary" && "$(lipo -archs "$binary")" == arm64 ]]
    cmp "$code/${binary##*/}" "$binary"
    codesign --verify --strict "$binary"
    if otool -L "$binary" | tail -n +2 | grep -Ev '^[[:space:]]*/(System/Library/|usr/lib/)'; then
        echo "Non-system library in ${binary##*/}" >&2
        exit 1
    fi
done
(cd "$tmp" && /usr/bin/shasum -a 256 "$archive" > "$archive.sha256" && /usr/bin/shasum -a 256 -c "$archive.sha256")
# The previous verified bundle remains in place until the new one passes.
if [[ -e "$bin/AmazMe.app" ]]; then mv "$bin/AmazMe.app" "$tmp/previous.app"; fi
if ! mv "$app" "$bin/AmazMe.app"; then
    if [[ -d "$tmp/previous.app" ]]; then mv "$tmp/previous.app" "$bin/AmazMe.app"; fi
    exit 1
fi
mv -f "$tmp/$archive" "$tmp/$archive.sha256" "$bin/"
printf 'AmazMe %s · %s/AmazMe.app\nArchive · %s/%s\n' "$release_ver" "$bin" "$bin" "$archive"
