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
release_ver="$(/bin/bash "$here/build_version.sh" "$bin")"
/usr/libexec/PlistBuddy -c "Set :CFBundleShortVersionString $release_ver" "$app/Contents/Info.plist"
/usr/libexec/PlistBuddy -c "Set :CFBundleVersion $release_ver" "$app/Contents/Info.plist"
plutil -lint "$app/Contents/Info.plist"

cp "$here/../../LICENSE" "$res/LICENSE"

# Stage Pi 1.12.0 compatibility host (amazme.pi-compat) into Contents/Resources/picompat.
# Core AmazMe builds and runs without Node; Pi extensions launch this resource on demand
# with the user's Node (>= 22.19). Production node_modules are staged cleanly when present
# or when AMAZME_PICOMPAT_STAGE_DEPS=1 is requested (never devDependencies, test/, or .DS_Store).
stage_picompat() {
    local src="$here/../picompat"
    local dst="$res/picompat"
    [[ -d "$src" && -f "$src/amazme-plugin.json" && -f "$src/package.json" && -f "$src/package-lock.json" && -d "$src/src" ]] || {
        echo "Missing native/picompat runtime files" >&2
        exit 1
    }
    mkdir -p "$dst"
    cp "$src/amazme-plugin.json" "$src/package.json" "$src/package-lock.json" "$dst/"
    /usr/bin/python3 -B - "$src" "$dst" "${AMAZME_PICOMPAT_NODE_MODULES:-}" <<'PY'
import json
import os
from pathlib import Path
import shutil
import sys

src = Path(sys.argv[1]).resolve()
dst = Path(sys.argv[2]).resolve()
nm_override = sys.argv[3].strip()

SKIP_NAMES = {".DS_Store", ".gitignore", ".bin", ".package-lock.json"}
SKIP_SUFFIXES = (".log", ".bak", ".node")
MACHO_MAGICS = (
    b"\xcf\xfa\xed\xfe", b"\xfe\xed\xfa\xcf",
    b"\xce\xfa\xed\xfe", b"\xfe\xed\xfa\xce",
    b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca",
    b"\xca\xfe\xba\xbf", b"\xbf\xba\xfe\xca",
)

def is_macho(path: Path) -> bool:
    try:
        with path.open("rb") as fh:
            head = fh.read(4)
        return head in MACHO_MAGICS
    except OSError:
        return False

def copy_clean_tree(src_dir: Path, dst_dir: Path):
    dst_dir.mkdir(parents=True, exist_ok=True)
    for root, dirs, files in os.walk(src_dir, followlinks=False):
        root_path = Path(root)
        rel = root_path.relative_to(src_dir)
        dirs[:] = [
            d for d in dirs
            if d not in SKIP_NAMES and d != "node_modules" and not (root_path / d).is_symlink()
        ]
        target_root = dst_dir / rel
        target_root.mkdir(parents=True, exist_ok=True)
        for f in files:
            if f in SKIP_NAMES or f.endswith(SKIP_SUFFIXES):
                continue
            fp = root_path / f
            if fp.is_symlink() or not fp.is_file():
                continue
            if is_macho(fp):
                raise SystemExit(f"Unexpected Mach-O binary in picompat resources: {fp}")
            shutil.copy2(fp, target_root / f)

copy_clean_tree(src / "src", dst / "src")

nm_src = Path(nm_override).resolve() if nm_override else (src / "node_modules")
if nm_src.is_dir():
    lock = json.loads((src / "package-lock.json").read_text(encoding="utf-8"))
    packages = lock.get("packages", {})
    prod_rel_paths = sorted(
        k for k, v in packages.items()
        if k.startswith("node_modules/") and not v.get("dev", False)
    )
    for rel_key in prod_rel_paths:
        pkg_rel = Path(rel_key).relative_to("node_modules")
        pkg_src = nm_src / pkg_rel
        if not pkg_src.is_dir() or pkg_src.is_symlink():
            continue
        copy_clean_tree(pkg_src, dst / "node_modules" / pkg_rel)
PY

    if [[ "${AMAZME_PICOMPAT_STAGE_DEPS:-0}" == "1" && ! -d "$dst/node_modules" ]]; then
        local npm_bin
        npm_bin="$(command -v npm || true)"
        [[ -n "$npm_bin" ]] || { echo "AMAZME_PICOMPAT_STAGE_DEPS=1 requires npm in PATH" >&2; exit 1; }
        local npm_args=(ci --omit=dev --ignore-scripts --no-audit --no-fund)
        if [[ "${BLOOD_OFFLINE:-0}" == "1" ]]; then npm_args+=(--offline); fi
        (cd "$dst" && "$npm_bin" "${npm_args[@]}")
        find "$dst/node_modules" -name '.bin' -type d -prune -exec rm -rf {} +
        rm -f "$dst/node_modules/.package-lock.json"
        find "$dst" \( -type l -o -name '*.node' -o -name '.DS_Store' -o -name '*.log' -o -name '*.bak' -o -name '.gitignore' \) -delete
    fi
}

verify_picompat() {
    local dir="$1"
    [[ -f "$dir/amazme-plugin.json" && -f "$dir/package.json" && -f "$dir/package-lock.json" && -f "$dir/src/cli.mjs" ]] || {
        echo "Incomplete picompat resources in $dir" >&2
        exit 1
    }
    [[ ! -e "$dir/test" && ! -e "$dir/.gitignore" ]] || {
        echo "Unexpected dev/test files in $dir" >&2
        exit 1
    }
    if find "$dir" \( -name '.DS_Store' -o -name '*.log' -o -name '*.bak' -o -name '*.node' -o -name '.bin' -o -name '.package-lock.json' -o -type l \) -print -quit | grep -q .; then
        echo "Unexpected .DS_Store, log, .node, .bin, lockfile, or symlink in $dir" >&2
        exit 1
    fi
    /usr/bin/python3 -B - "$dir" <<'PY'
from pathlib import Path
import sys

root = Path(sys.argv[1]).resolve()
MACHO_MAGICS = (
    b"\xcf\xfa\xed\xfe", b"\xfe\xed\xfa\xcf",
    b"\xce\xfa\xed\xfe", b"\xfe\xed\xfa\xce",
    b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca",
    b"\xca\xfe\xba\xbf", b"\xbf\xba\xfe\xca",
)
for entry in root.rglob("*"):
    if entry.is_symlink():
        raise SystemExit(f"Unexpected symlink in picompat resources: {entry}")
    if entry.name.endswith(".node"):
        raise SystemExit(f"Unexpected .node addon in picompat resources: {entry}")
    if entry.is_file():
        with entry.open("rb") as fh:
            if fh.read(4) in MACHO_MAGICS:
                raise SystemExit(f"Unexpected Mach-O binary in picompat resources: {entry}")
PY
    if grep -rnE '(/Users/|/home/)' "$dir/amazme-plugin.json" "$dir/package.json" "$dir/package-lock.json" "$dir/src" >/dev/null 2>&1; then
        echo "Machine path leaked into $dir" >&2
        exit 1
    fi
}

stage_picompat
verify_picompat "$res/picompat"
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
    if [[ ! -d "$res/picompat/node_modules" && "${AMAZME_ALLOW_MISSING_PICOMPAT_DEPS:-0}" != "1" ]]; then
        echo "Release signing requires Contents/Resources/picompat/node_modules (set AMAZME_PICOMPAT_STAGE_DEPS=1 or pre-install native/picompat/node_modules)" >&2
        exit 1
    fi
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
verify_picompat "$copy/Contents/Resources/picompat"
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
