// macOS foreground QA for one launched test binary. No Accessibility prompts,
// clipboard, input-source switching, System Events or global event posting.
// swiftc native/qa/window.swift -o "$TMPDIR/window"
// window PID ABSOLUTE_BINARY activate|wait|number|info|geometry|close|latency
// window PID ABSOLUTE_BINARY ctrl-c|select-all|tab|cmd-return|cmd-dot|cmd-w|cmd-q|escape|return|shift-return|space
// window PID ABSOLUTE_BINARY press 'Button title'  OR  cancel-panel 'Dialog title'
// window PID ABSOLUTE_BINARY type 'Unicode text'  OR  keys 'pinyin'
import AppKit
import ApplicationServices
import Carbon.HIToolbox
import Darwin

private func stop(_ reason: String) -> Never {
    FileHandle.standardError.write(Data("window: \(reason)\n".utf8))
    exit(1)
}

private let args = CommandLine.arguments
guard args.count == 4 || args.count == 5, let pid = pid_t(args[1]), pid > 1,
      args[2].hasPrefix("/"), FileManager.default.isExecutableFile(atPath: args[2]) else {
    stop("expected PID, absolute executable path, operation and optional text")
}
private let expected = URL(fileURLWithPath: args[2]).resolvingSymlinksInPath().path
private let action = args[3]
guard (action == "type" || action == "keys" || action == "press" || action == "cancel-panel") == (args.count == 5) else { stop("unexpected arguments") }

private func verifyIdentity() {
    var bytes = [UInt8](repeating: 0, count: 4096)
    let n = bytes.withUnsafeMutableBytes { proc_pidpath(pid, $0.baseAddress, UInt32($0.count)) }
    guard n > 0, let name = String(bytes: bytes.prefix(Int(n)), encoding: .utf8),
          URL(fileURLWithPath: name).resolvingSymlinksInPath().path == expected else {
        stop("process exited or executable path mismatch")
    }
}

private func pause(_ delay: TimeInterval) {
    RunLoop.current.run(until: Date(timeIntervalSinceNow: delay))
}

// Keep only the specified process's normal window number. A second window
// (including an open dialog) makes the target ambiguous.
private func number() -> UInt32? {
    let windows = CGWindowListCopyWindowInfo([.optionOnScreenOnly, .excludeDesktopElements], 0)
    let own = (windows as? [[String: Any]] ?? []).compactMap { row -> UInt32? in
        guard row[kCGWindowOwnerPID as String] as? pid_t == pid,
              row[kCGWindowLayer as String] as? Int == 0 else { return nil }
        return row[kCGWindowNumber as String] as? UInt32
    }
    guard own.count <= 1 else { stop("multiple visible target windows") }
    return own.first
}

private func waitForWindow() -> (NSRunningApplication, UInt32) {
    let until = ProcessInfo.processInfo.systemUptime + 8
    repeat {
        verifyIdentity()
        if let app = NSRunningApplication(processIdentifier: pid), let id = number() { return (app, id) }
        pause(0.05)
    } while ProcessInfo.processInfo.systemUptime < until
    stop("no visible target window within 8 seconds")
}

private func attribute(_ object: AXUIElement, _ key: String) -> CFTypeRef? {
    var owner: pid_t = 0
    var result: CFTypeRef?
    guard AXUIElementGetPid(object, &owner) == .success, owner == pid,
          AXUIElementCopyAttributeValue(object, key as CFString, &result) == .success else { return nil }
    return result
}

private func element(_ object: AXUIElement, _ key: String) -> AXUIElement? {
    guard let value = attribute(object, key), CFGetTypeID(value) == AXUIElementGetTypeID() else { return nil }
    let result = value as! AXUIElement
    var owner: pid_t = 0
    guard AXUIElementGetPid(result, &owner) == .success, owner == pid else { return nil }
    return result
}

private func summary(_ item: AXUIElement) -> [String: String] {
    let role = attribute(item, kAXRoleAttribute) as? String ?? ""
    var row = ["role": role]
    if attribute(item, kAXSubroleAttribute) as? String == kAXSecureTextFieldSubrole { return row }
    for (name, key) in [("title", kAXTitleAttribute), ("description", kAXDescriptionAttribute), ("value", kAXValueAttribute)] {
        if let s = attribute(item, key) as? String, !s.isEmpty { row[name] = String(s.prefix(180)) }
    }
    if role == kAXButtonRole, let selected = attribute(item, kAXSelectedAttribute) as? Bool {
        row["selected"] = selected ? "yes" : "no"
    }
    if action == "geometry", role == kAXButtonRole,
       let pos = attribute(item, kAXPositionAttribute), let size = attribute(item, kAXSizeAttribute),
       CFGetTypeID(pos) == AXValueGetTypeID(), CFGetTypeID(size) == AXValueGetTypeID() {
        var point = CGPoint.zero
        var extent = CGSize.zero
        if AXValueGetValue(pos as! AXValue, .cgPoint, &point),
           AXValueGetValue(size as! AXValue, .cgSize, &extent) {
            row["subrole"] = attribute(item, kAXSubroleAttribute) as? String
            row["midY"] = String(Double(point.y + extent.height / 2))
            row["midX"] = String(Double(point.x + extent.width / 2))
        }
    }
    return row
}

private func inputSource() -> String {
    guard let source = TISCopyCurrentKeyboardInputSource()?.takeRetainedValue(),
          let p = TISGetInputSourceProperty(source, kTISPropertyInputSourceID) else { return "" }
    return Unmanaged<CFString>.fromOpaque(p).takeUnretainedValue() as String
}

private let (app, windowID) = waitForWindow()
private let ax = AXUIElementCreateApplication(pid)
AXUIElementSetMessagingTimeout(ax, 0.5)

private func focusIssue() -> String? {
    if app.isTerminated { return "target exited" }
    if NSWorkspace.shared.frontmostApplication?.processIdentifier != pid { return "target is not frontmost" }
    if !app.isActive { return "target is inactive" }
    if attribute(ax, kAXFrontmostAttribute) as? Bool == false { return "target AX focus lost" }
    return nil
}

private func active() -> Bool { focusIssue() == nil }

private func requireFocus() {
    verifyIdentity()
    if let reason = focusIssue() { stop("\(action): \(reason)") }
    guard number() == windowID else { stop("\(action): target window changed") }
}

private func info() {
    verifyIdentity()
    var result: [String: Any] = ["pid": pid, "window": windowID, "active": active(),
                                 "inputSource": inputSource(), "postAllowed": CGPreflightPostEventAccess()]
    if let focused = element(ax, kAXFocusedUIElementAttribute) { result["focused"] = summary(focused) }
    if let window = element(ax, kAXFocusedWindowAttribute) ?? element(ax, kAXMainWindowAttribute) {
        var rows: [[String: String]] = []
        func append(_ node: AXUIElement, depth: Int) {
            // A three-column window includes the virtualized transcript before the inspector.
            guard depth <= 12, rows.count < 320 else { return }
            rows.append(summary(node))
            let children = attribute(node, kAXChildrenAttribute) as? [AXUIElement] ?? []
            for child in children.prefix(64) { append(child, depth: depth + 1) }
        }
        append(window, depth: 0)
        result["ax"] = rows
    }
    guard let data = try? JSONSerialization.data(withJSONObject: result, options: [.sortedKeys]) else { stop("invalid AX response") }
    print(String(decoding: data, as: UTF8.self))
}

@discardableResult
private func send(_ code: CGKeyCode, _ flags: CGEventFlags = [], text: String = "", interval: TimeInterval = 0.12, repeated: Bool = false) -> TimeInterval {
    guard CGPreflightPostEventAccess(), let source = CGEventSource(stateID: .privateState),
          let down = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: true),
          let up = CGEvent(keyboardEventSource: source, virtualKey: code, keyDown: false) else {
        stop("event posting unavailable")
    }
    down.flags = flags
    up.flags = flags
    if !text.isEmpty {
        let utf16 = Array(text.utf16)
        down.keyboardSetUnicodeString(stringLength: utf16.count, unicodeString: utf16)
    }
    if repeated { down.setIntegerValueField(.keyboardEventAutorepeat, value: 1) }
    requireFocus()
    let posted = ProcessInfo.processInfo.systemUptime
    down.postToPid(pid)
    up.postToPid(pid)
    // PID delivery is asynchronous. Exiting immediately can drop single keys
    // during IME composition. Confirm the actual effect via AX and service state.
    if interval > 0 { pause(interval) }
    return posted
}

switch action {
case "wait", "number": print(windowID)
case "info", "geometry": info()
case "activate":
    verifyIdentity()
    if !active() {
        _ = app.activate(options: [])
        if !active() {
            verifyIdentity()
            AXUIElementSetAttributeValue(ax, kAXFrontmostAttribute as CFString, kCFBooleanTrue)
        }
    }
    let until = ProcessInfo.processInfo.systemUptime + 3
    while !active(), ProcessInfo.processInfo.systemUptime < until { pause(0.05) }
    requireFocus()
    print(windowID)
case "press", "cancel-panel":
    var matches: [AXUIElement] = []
    func search(_ item: AXUIElement, _ depth: Int) {
        guard depth <= 12 else { return }
        if attribute(item, kAXRoleAttribute) as? String == kAXButtonRole {
            // BloodlineUI rows can carry their accessible name as a value.
            let title = attribute(item, kAXTitleAttribute) as? String
            let name = title ?? (attribute(item, kAXValueAttribute) as? String)
            if action == "cancel-panel" {
                let identifier = attribute(item, kAXIdentifierAttribute) as? String
                if identifier == "NSNavCancelButton" || name == "Cancel" || name == "取消" { matches.append(item) }
            } else if name == args[4] { matches.append(item) }
        }
        for child in attribute(item, kAXChildrenAttribute) as? [AXUIElement] ?? [] {
            search(child, depth + 1)
        }
    }
    guard let window = element(ax, kAXFocusedWindowAttribute) else { stop("no focused window") }
    if action == "cancel-panel" {
        guard attribute(window, kAXTitleAttribute) as? String == args[4] else { stop("unexpected panel title") }
        if let cancel = element(window, kAXCancelButtonAttribute) { matches.append(cancel) }
    }
    if matches.isEmpty { search(window, 0) }
    guard matches.count == 1, let button = matches.first,
          (attribute(button, kAXEnabledAttribute) as? Bool) != false else { stop("no unique enabled button") }
    requireFocus()
    guard AXUIElementPerformAction(button, kAXPressAction as CFString) == .success else { stop("AX press failed") }
case "close":
    guard let window = element(ax, kAXFocusedWindowAttribute),
          let button = element(window, kAXCloseButtonAttribute) else { stop("no AX close button") }
    requireFocus()
    guard AXUIElementPerformAction(button, kAXPressAction as CFString) == .success else { stop("AX close failed") }
case "cmd-comma": send(43, .maskCommand)
case "cmd-backslash": send(42, .maskCommand)
case "cmd-shift-backslash": send(42, [.maskCommand, .maskShift])
case "cmd-return": send(36, .maskCommand)
case "cmd-z": send(6, .maskCommand)
case "cmd-shift-z": send(6, [.maskCommand, .maskShift])
case "cmd-f": send(3, .maskCommand)
case "cmd-j": send(38, .maskCommand)
case "cmd-r": send(15, .maskCommand)
case "cmd-shift-a": send(0, [.maskCommand, .maskShift])
case "cmd-shift-o": send(31, [.maskCommand, .maskShift])
case "cmd-d": send(2, .maskCommand)
case "ctrl-c": send(8, .maskControl)
case "tab": send(48)
case "shift-tab": send(48, .maskShift)
case "page-up": send(116)
case "page-down": send(121)
case "home": send(115)
case "repeat-return": send(36, repeated: true)
case "repeat-space": send(49, repeated: true)
case "opt-tab": send(48, .maskAlternate)
case "right": send(124)
case "left": send(123)
case "down": send(125)
case "select-all": send(0, .maskCommand)
case "backspace": send(51)
case "cmd-dot": send(47, .maskCommand)
case "cmd-w": send(13, .maskCommand)
case "cmd-q": send(12, .maskCommand)
case "escape": send(53)
case "return": send(36)
case "shift-return": send(36, .maskShift)
case "space": send(49)
case "latency":
    // Compare delivered Unicode input with the app's Accessibility value.
    // Do not sample unrelated windows, read arbitrary text or send Return.
    let fixture = ["测", "试", "输", "入"]
    let clock = ProcessInfo.processInfo
    var expectedText = ""
    var samples: [Double] = []
    for i in 0..<100 {
        requireFocus()
        guard let focus = element(ax, kAXFocusedUIElementAttribute),
              attribute(focus, kAXDescriptionAttribute) as? String == "对话输入",
              ((attribute(focus, kAXValueAttribute) as? String) ?? "") == expectedText else {
            stop("run the latency probe with an empty, focused test composer")
        }
        let text = fixture[i % fixture.count]
        expectedText += text
        let start = send(0, text: text, interval: 0)
        repeat {
            if let editor = element(ax, kAXFocusedUIElementAttribute),
               attribute(editor, kAXValueAttribute) as? String == expectedText { break }
            guard clock.systemUptime - start < 0.75 else {
                stop("input \(i + 1) did not reach AX")
            }
            pause(0.001)
        } while true
        samples.append((clock.systemUptime - start) * 1000)
    }
    requireFocus()
    samples.sort()
    print(String(format: "100 Unicode inputs, event to AX value (ms), p50 %.2f, p95 %.2f, max %.2f",
                 samples[49], samples[94], samples[99]))
case "type", "keys":
    let input = args[4]
    guard !input.isEmpty, input.utf16.count <= 256,
          input.rangeOfCharacter(from: .controlCharacters) == nil,
          input.allSatisfy({ $0.utf16.count <= 20 }) else { stop("expected 1–256 printable UTF-16 units") }
    let codes: [CGKeyCode] = [0,11,8,2,14,3,5,4,34,38,40,37,46,45,31,35,12,15,1,17,32,9,13,7,16,6]
    if action == "keys" && !input.utf8.allSatisfy({ (97...122).contains($0) }) { stop("keys accepts only a-z") }
    for char in input {
        if action == "keys", let ascii = char.asciiValue { send(codes[Int(ascii - 97)], interval: 0.04) }
        else { send(0, text: String(char), interval: 0.04) }
    }
default: stop("unknown operation")
}
