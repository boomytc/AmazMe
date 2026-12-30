#!/usr/bin/env python3
"""Offline QA verification for amazme-ax (macOS AX tree, Apple Vision OCR, focus guard & service policy gate)."""
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

sys.path.insert(0, str(Path(__file__).resolve().parent))
import service_test


def make_text_png(path: Path, text: str) -> None:
    """Render a crisp local PNG with CoreGraphics/CoreText in a temporary file for Vision OCR testing."""
    swift = f"""
import CoreGraphics
import CoreText
import ImageIO
import Foundation
let w = 640, h = 160
let cs = CGColorSpaceCreateDeviceRGB()
let ctx = CGContext(data: nil, width: w, height: h, bitsPerComponent: 8, bytesPerRow: 0, space: cs, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
ctx.setFillColor(red: 1, green: 1, blue: 1, alpha: 1)
ctx.fill(CGRect(x: 0, y: 0, width: w, height: h))
let font = CTFontCreateWithName("Helvetica-Bold" as CFString, 42, nil)
let attrs: [NSAttributedString.Key: Any] = [
    NSAttributedString.Key(kCTFontAttributeName as String): font,
    NSAttributedString.Key(kCTForegroundColorAttributeName as String): CGColor(red: 0, green: 0, blue: 0, alpha: 1)
]
let line = CTLineCreateWithAttributedString(NSAttributedString(string: "{text}", attributes: attrs))
ctx.textPosition = CGPoint(x: 32, y: 60)
CTLineDraw(line, ctx)
let img = ctx.makeImage()!
let dest = CGImageDestinationCreateWithURL(URL(fileURLWithPath: "{path}") as CFURL, "public.png" as CFString, 1, nil)!
CGImageDestinationAddImage(dest, img, nil)
CGImageDestinationFinalize(dest)
"""
    subprocess.run(["/usr/bin/swift", "-"], input=swift, text=True, check=True)


def main() -> None:
    bindir = Path(sys.argv[1]).resolve()
    ax_bin = bindir / "amazme-ax"
    assert ax_bin.is_file(), f"missing {ax_bin}"

    # 1. Verify system-library-only arm64 linkage (zero AppKit/WebKit/SwiftUI).
    otool = subprocess.check_output(["/usr/bin/otool", "-L", str(ax_bin)], text=True)
    for line in otool.splitlines()[1:]:
        dep = line.strip().split(" ", 1)[0]
        assert dep.startswith("/System/Library/") or dep.startswith("/usr/lib/"), f"unexpected dylib: {dep}"
        assert "AppKit" not in dep and "WebKit" not in dep and "SwiftUI" not in dep, f"forbidden UI lib: {dep}"

    # 2. Probe + focus-status + dry-run click (zero OS input emitted).
    probe = json.loads(subprocess.check_output([str(ax_bin), "probe"], text=True))
    assert probe["ok"] is True and probe["vision_ocr"] is True
    focus = json.loads(subprocess.check_output([str(ax_bin), "focus-status", "--pid", str(os.getpid())], text=True))
    assert focus["ok"] is True and focus["target_pid"] == os.getpid()
    dry = json.loads(subprocess.check_output([str(ax_bin), "click", "--pid", str(os.getpid()), "--x", "100", "--y", "100", "--dry-run"], text=True))
    assert dry["ok"] is True and dry["dry_run"] is True

    # 3. Real on-device Apple Vision OCR on a freshly generated temporary PNG!
    with tempfile.TemporaryDirectory(prefix="amazme-ax-qa-") as td:
        png = Path(td) / "ocr.png"
        make_text_png(png, "AMAZME VISION 2026")
        ocr = json.loads(subprocess.check_output([str(ax_bin), "ocr", "--image", str(png)], text=True))
        assert ocr["ok"] is True and ocr["text_only"] is True
        assert "AMAZME" in ocr["text"].upper() and "2026" in ocr["text"], f"unexpected OCR: {ocr}"

        # 4. Core service policy gate on computer_use (probe, dry_run, no_images_directive deny, confirm_each click gate).
        with service_test.Lab(bindir) as lab:
            s = lab.ask("agent", flow=dict(op="create", id="cu-c1", session="cu1", folder=str(lab.folder)))
            assert s["flow"]["status"] == "ok"
            p_res = lab.ask("agent", flow=dict(op="computer_use", session="cu1", text=json.dumps({"action": "probe"})))
            assert p_res["flow"]["status"] == "ok" and json.loads(p_res["flow"]["content"])["vision_ocr"] is True
            o_res = lab.ask("agent", flow=dict(op="computer_use", session="cu1", text=json.dumps({
                "action": "ocr", "image": str(png), "dry_run": False
            })))
            # Under default confirm_each shield, non-dry_run OCR requires approval unless dry_run or task_auth!
            assert o_res["flow"]["status"] == "require_approval", o_res
            # Screenshot with no_images_directive is HARD denied!
            ni_res = lab.ask("agent", flow=dict(op="computer_use", session="cu1", text=json.dumps({
                "action": "screenshot", "no_images_directive": True
            })))
            assert ni_res["flow"]["status"] == "deny", ni_res
            # Dry-run click is allowed safely with zero OS click!
            dr_res = lab.ask("agent", flow=dict(op="computer_use", session="cu1", text=json.dumps({
                "action": "click", "pid": os.getpid(), "x": 100, "y": 100, "dry_run": True
            })))
            assert dr_res["flow"]["status"] == "ok" and json.loads(dr_res["flow"]["content"])["dry_run"] is True
            # Enable task_auth -> text-only OCR succeeds through core service!
            r_auth = lab.ask("agent", flow=dict(op="automation_set", id="cu-a1", session="cu1", text=json.dumps({
                "sid": "cu1", "shield": "task_auth", "phase": "before_dispatch", "last_action": "grant"
            })))
            assert r_auth["flow"]["status"] == "ok", r_auth
            o_ok = lab.ask("agent", flow=dict(op="computer_use", session="cu1", text=json.dumps({
                "action": "ocr", "image": str(png), "ocr_text_only": True
            })))
            assert o_ok["flow"]["status"] == "ok" and "AMAZME" in json.loads(o_ok["flow"]["content"])["text"].upper()
            # Trigger human takeover -> immediately blocks subsequent automatic calls!
            r_tk = lab.ask("agent", flow=dict(op="automation_set", id="cu-a2", session="cu1", text=json.dumps({
                "sid": "cu1", "shield": "task_auth", "phase": "before_dispatch", "last_action": "human_takeover"
            })))
            assert r_tk["flow"]["status"] == "ok", r_tk
            blocked = lab.ask("agent", flow=dict(op="computer_use", session="cu1", text=json.dumps({
                "action": "ocr", "image": str(png), "ocr_text_only": True
            })))
            assert blocked["flow"]["status"] == "require_approval", blocked

    print("ok • amazme-ax system-only linkage, real Apple Vision OCR, dry_run and core service policy/takeover gates")


if __name__ == "__main__":
    main()
