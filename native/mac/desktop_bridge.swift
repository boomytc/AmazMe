// Narrow macOS platform bridge for AmazMe Mac Computer Use.
// Links ONLY Apple system frameworks (Foundation, ApplicationServices, CoreGraphics, Vision, ImageIO).
// All permissions, shield modes, 600ms focus policy, human takeover, and 4-phase attribution live in Blood.
import Foundation
import ApplicationServices
import CoreGraphics
import Vision
import ImageIO

struct ProbeOut: Encodable {
    let ok: Bool
    let ax_trusted: Bool
    let vision_ocr: Bool
    let cua_driver_path: String
    let cua_driver_ready: Bool
}

struct FocusOut: Encodable {
    let ok: Bool
    let target_pid: Int32
    let front_pid: Int32
    let target_is_front: Bool
    let mouse_button_down: Bool
}

struct AXNodeOut: Encodable {
    let index: Int
    let role: String
    let title: String
    let description: String
    let value: String
    let row_context: String
    let x: Double
    let y: Double
    let w: Double
    let h: Double
}

struct AXTreeOut: Encodable {
    let ok: Bool
    let pid: Int32
    let page: Int
    let page_size: Int
    let total_nodes: Int
    let pages: Int
    let truncated: Bool
    let nodes: [AXNodeOut]
    let error: String
}

struct OCRBlock: Encodable {
    let text: String
    let confidence: Double
    let x: Double
    let y: Double
    let w: Double
    let h: Double
}

struct OCROut: Encodable {
    let ok: Bool
    let text_only: Bool
    let text: String
    let blocks: [OCRBlock]
    let error: String
}

struct ClickOut: Encodable {
    let ok: Bool
    let dry_run: Bool
    let driver: String
    let pid: Int32
    let x: Double
    let y: Double
    let error: String
}

func emitJSON<T: Encodable>(_ value: T) {
    let enc = JSONEncoder()
    if let data = try? enc.encode(value), let str = String(data: data, encoding: .utf8) {
        FileHandle.standardOutput.write(Data((str + "\n").utf8))
    }
}

func findCuaDriver() -> String {
    let fm = FileManager.default
    if let env = ProcessInfo.processInfo.environment["AMAZME_CUA_BIN"], !env.isEmpty, fm.isExecutableFile(atPath: env) {
        return env
    }
    let homeLocal = (NSHomeDirectory() as NSString).appendingPathComponent(".local/bin/cua-driver")
    if fm.isExecutableFile(atPath: homeLocal) { return homeLocal }
    for dir in ["/opt/homebrew/bin", "/usr/local/bin"] {
        let p = (dir as NSString).appendingPathComponent("cua-driver")
        if fm.isExecutableFile(atPath: p) { return p }
    }
    return ""
}

func frontmostWindowPID() -> Int32 {
    guard let list = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], kCGNullWindowID) as? [[String: Any]] else {
        return 0
    }
    for win in list {
        let layer = (win[kCGWindowLayer as String] as? Int) ?? -1
        if layer == 0, let pid = win[kCGWindowOwnerPID as String] as? Int32, pid > 0 {
            return pid
        }
    }
    return 0
}

func leftMouseDown() -> Bool {
    return CGEventSource.buttonState(.combinedSessionState, button: .left)
}

func axStringAttr(_ el: AXUIElement, _ attr: String) -> String {
    var raw: CFTypeRef?
    guard AXUIElementCopyAttributeValue(el, attr as CFString, &raw) == .success, let val = raw else { return "" }
    if let s = val as? String { return s }
    if let n = val as? NSNumber { return n.stringValue }
    return ""
}

func axFrame(_ el: AXUIElement) -> CGRect {
    var posRef: CFTypeRef?
    var sizeRef: CFTypeRef?
    var pt = CGPoint.zero
    var sz = CGSize.zero
    if AXUIElementCopyAttributeValue(el, kAXPositionAttribute as CFString, &posRef) == .success,
       let pv = posRef, CFGetTypeID(pv) == AXValueGetTypeID() {
        AXValueGetValue(pv as! AXValue, .cgPoint, &pt)
    }
    if AXUIElementCopyAttributeValue(el, kAXSizeAttribute as CFString, &sizeRef) == .success,
       let sv = sizeRef, CFGetTypeID(sv) == AXValueGetTypeID() {
        AXValueGetValue(sv as! AXValue, .cgSize, &sz)
    }
    return CGRect(origin: pt, size: sz)
}

func readAXTree(pid: Int32, page: Int, pageSize: Int) -> AXTreeOut {
    guard AXIsProcessTrusted() else {
        return AXTreeOut(ok: false, pid: pid, page: page, page_size: pageSize, total_nodes: 0, pages: 0, truncated: false, nodes: [], error: "未授予 macOS 辅助功能权限。")
    }
    let clampedPage = max(1, page)
    let clampedSize = max(1, min(pageSize, 80))
    let maxCap = 640
    let root = AXUIElementCreateApplication(pid)
    var queue: [(AXUIElement, String)] = [(root, "")]
    var collected: [AXNodeOut] = []
    var truncated = false
    var idx = 0

    while !queue.isEmpty {
        if collected.count >= maxCap {
            truncated = true
            break
        }
        let (el, parentCtx) = queue.removeFirst()
        let role = axStringAttr(el, kAXRoleAttribute)
        let title = axStringAttr(el, kAXTitleAttribute)
        let desc = axStringAttr(el, kAXDescriptionAttribute)
        let val = axStringAttr(el, kAXValueAttribute)
        let f = axFrame(el)
        let rowCtx = role == "AXRow" ? (title.isEmpty ? desc : title) : parentCtx
        if !role.isEmpty {
            let trimmedVal = val.count > 120 ? String(val.prefix(120)) : val
            collected.append(AXNodeOut(
                index: idx, role: role, title: title, description: desc, value: trimmedVal,
                row_context: rowCtx, x: Double(f.origin.x), y: Double(f.origin.y),
                w: Double(f.size.width), h: Double(f.size.height)
            ))
            idx += 1
        }
        var childrenRef: CFTypeRef?
        if AXUIElementCopyAttributeValue(el, kAXChildrenAttribute as CFString, &childrenRef) == .success,
           let children = childrenRef as? [AXUIElement] {
            for ch in children {
                if collected.count + queue.count >= maxCap + 1 {
                    truncated = true
                    break
                }
                queue.append((ch, rowCtx))
            }
        }
    }

    let total = collected.count
    let totalPages = total == 0 ? 1 : ((total + clampedSize - 1) / clampedSize)
    let start = (clampedPage - 1) * clampedSize
    let slice: [AXNodeOut] = start < total ? Array(collected[start..<min(start + clampedSize, total)]) : []
    return AXTreeOut(
        ok: true, pid: pid, page: clampedPage, page_size: clampedSize,
        total_nodes: total, pages: totalPages, truncated: truncated, nodes: slice, error: ""
    )
}

func runVisionOCR(imagePath: String) -> OCROut {
    let url = URL(fileURLWithPath: imagePath)
    guard let src = CGImageSourceCreateWithURL(url as CFURL, nil),
          let cgImg = CGImageSourceCreateImageAtIndex(src, 0, nil) else {
        return OCROut(ok: false, text_only: true, text: "", blocks: [], error: "无法读取待识别图片：\(imagePath)")
    }
    let req = VNRecognizeTextRequest()
    req.recognitionLevel = .accurate
    req.usesLanguageCorrection = true
    req.recognitionLanguages = ["zh-Hans", "en-US"]
    let handler = VNImageRequestHandler(cgImage: cgImg, options: [:])
    do {
        try handler.perform([req])
    } catch {
        return OCROut(ok: false, text_only: true, text: "", blocks: [], error: "Apple Vision OCR 执行失败：\(error.localizedDescription)")
    }
    let observations = req.results ?? []
    var blocks: [OCRBlock] = []
    var lines: [String] = []
    for obs in observations {
        guard let top = obs.topCandidates(1).first else { continue }
        let box = obs.boundingBox
        blocks.append(OCRBlock(
            text: top.string, confidence: Double(top.confidence),
            x: Double(box.origin.x), y: Double(box.origin.y),
            w: Double(box.size.width), h: Double(box.size.height)
        ))
        lines.append(top.string)
    }
    return OCROut(ok: true, text_only: true, text: lines.joined(separator: "\n"), blocks: blocks, error: "")
}

func runClick(pid: Int32, x: Double, y: Double, dryRun: Bool, backgroundBind: Bool, useCua: Bool) -> ClickOut {
    if dryRun {
        return ClickOut(ok: true, dry_run: true, driver: useCua ? "cua-driver" : "ax", pid: pid, x: x, y: y, error: "")
    }
    if !backgroundBind && leftMouseDown() {
        return ClickOut(ok: false, dry_run: false, driver: "ax", pid: pid, x: x, y: y, error: "检测到鼠标按键按下，已延迟拒绝点击。")
    }
    if !backgroundBind {
        let front = frontmostWindowPID()
        if pid > 0 && front != pid {
            return ClickOut(ok: false, dry_run: false, driver: "ax", pid: pid, x: x, y: y, error: "目标进程未处于前台焦点 (front=\(front), target=\(pid))。")
        }
    }
    if useCua {
        let cua = findCuaDriver()
        guard !cua.isEmpty else {
            return ClickOut(ok: false, dry_run: false, driver: "cua-driver", pid: pid, x: x, y: y, error: "未检测到本机 cua-driver。")
        }
        let proc = Process()
        proc.executableURL = URL(fileURLWithPath: cua)
        proc.arguments = ["click", "--x", "\(Int(x))", "--y", "\(Int(y))"]
        do {
            try proc.run()
            proc.waitUntilExit()
            return ClickOut(ok: proc.terminationStatus == 0, dry_run: false, driver: "cua-driver", pid: pid, x: x, y: y,
                            error: proc.terminationStatus == 0 ? "" : "cua-driver 退出码 \(proc.terminationStatus)")
        } catch {
            return ClickOut(ok: false, dry_run: false, driver: "cua-driver", pid: pid, x: x, y: y, error: error.localizedDescription)
        }
    }
    let pt = CGPoint(x: x, y: y)
    guard let down = CGEvent(mouseEventSource: nil, mouseType: .leftMouseDown, mouseCursorPosition: pt, mouseButton: .left),
          let up = CGEvent(mouseEventSource: nil, mouseType: .leftMouseUp, mouseCursorPosition: pt, mouseButton: .left) else {
        return ClickOut(ok: false, dry_run: false, driver: "ax", pid: pid, x: x, y: y, error: "无法构造鼠标事件。")
    }
    down.post(tap: .cghidEventTap)
    up.post(tap: .cghidEventTap)
    return ClickOut(ok: true, dry_run: false, driver: "ax", pid: pid, x: x, y: y, error: "")
}

func argVal(_ args: [String], _ flag: String) -> String? {
    if let i = args.firstIndex(of: flag), i + 1 < args.count { return args[i + 1] }
    return nil
}

let args = CommandLine.arguments
let cmd = args.count > 1 ? args[1] : "probe"

switch cmd {
case "probe":
    let cua = findCuaDriver()
    emitJSON(ProbeOut(ok: true, ax_trusted: AXIsProcessTrusted(), vision_ocr: true, cua_driver_path: cua, cua_driver_ready: !cua.isEmpty))
    exit(0)
case "focus-status":
    let targetPid = Int32(argVal(args, "--pid") ?? "0") ?? 0
    let front = frontmostWindowPID()
    emitJSON(FocusOut(ok: true, target_pid: targetPid, front_pid: front, target_is_front: targetPid > 0 && front == targetPid, mouse_button_down: leftMouseDown()))
    exit(0)
case "ax-tree":
    let pid = Int32(argVal(args, "--pid") ?? "0") ?? 0
    let page = Int(argVal(args, "--page") ?? "1") ?? 1
    let pageSize = Int(argVal(args, "--page-size") ?? "80") ?? 80
    let out = readAXTree(pid: pid, page: page, pageSize: pageSize)
    emitJSON(out)
    exit(out.ok ? 0 : 1)
case "ocr":
    guard let img = argVal(args, "--image") else {
        emitJSON(OCROut(ok: false, text_only: true, text: "", blocks: [], error: "missing --image"))
        exit(2)
    }
    let out = runVisionOCR(imagePath: img)
    emitJSON(out)
    exit(out.ok ? 0 : 1)
case "click":
    let pid = Int32(argVal(args, "--pid") ?? "0") ?? 0
    let x = Double(argVal(args, "--x") ?? "0") ?? 0
    let y = Double(argVal(args, "--y") ?? "0") ?? 0
    let dryRun = args.contains("--dry-run")
    let bgBind = args.contains("--background-bind")
    let useCua = argVal(args, "--driver") == "cua"
    let out = runClick(pid: pid, x: x, y: y, dryRun: dryRun, backgroundBind: bgBind, useCua: useCua)
    emitJSON(out)
    exit(out.ok ? 0 : 1)
default:
    emitJSON(ProbeOut(ok: false, ax_trusted: false, vision_ocr: false, cua_driver_path: "", cua_driver_ready: false))
    exit(2)
}
