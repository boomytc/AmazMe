import AppKit
import Quartz

/// Called synchronously with the event and borrowed UTF-8 bytes.
public typealias Report = @convention(c) (Int32, UnsafePointer<UInt8>, Int) -> Void

@MainActor
func send(_ report: Report, _ kind: Int32, _ text: String = "") {
	text.utf8CString.withUnsafeBytes {
		report(kind, $0.baseAddress!.assumingMemoryBound(to: UInt8.self), $0.count - 1)
	}
}

@MainActor
private final class SurfaceText: NSTextView {
	var report: Report?
	var terminal = false
	var route: Int32 = 0
	var trackingMouse = false
	var alternateWheel = false
	var firstRow = 0
	var cell = NSSize(width: 8, height: 16)
	private var held: String?
	private var wheel: CGFloat = 0
	private var tracking: NSTrackingArea?
	override func updateTrackingAreas() {
		super.updateTrackingAreas()
		if let tracking {
			removeTrackingArea(tracking)
			self.tracking = nil
		}
		if terminal {
			let area = NSTrackingArea(
				rect: .zero, options: [.activeInKeyWindow, .mouseMoved, .inVisibleRect], owner: self, userInfo: nil)
			addTrackingArea(area)
			tracking = area
		}
	}
	private func pointer(_ e: NSEvent, _ action: String, _ button: String, _ count: Int = 1) {
		guard let report else { return }
		let point = convert(e.locationInWindow, from: nil)
		let col = Int(floor((point.x - textContainerOrigin.x - (textContainer?.lineFragmentPadding ?? 0)) / cell.width))
		let row = Int(floor((point.y - textContainerOrigin.y) / cell.height)) - firstRow
		let values: [Any] = [
			action, button, col, row, Int(cell.width.rounded()), Int(cell.height.rounded()),
			e.modifierFlags.contains(.control), e.modifierFlags.contains(.option), count,
		]
		if let bytes = try? JSONSerialization.data(withJSONObject: values) {
			send(report, route + 13, String(decoding: bytes, as: UTF8.self))
		}
	}
	private func down(_ e: NSEvent, _ button: String) -> Bool {
		guard trackingMouse, !e.modifierFlags.contains(.shift) else { return false }
		window?.makeFirstResponder(self)
		held = button
		pointer(e, "press", button)
		return true
	}
	private func drag(_ e: NSEvent) -> Bool {
		guard let held else { return false }
		pointer(e, "motion", held)
		return true
	}
	private func up(_ e: NSEvent) -> Bool {
		guard let held else { return false }
		pointer(e, "release", held)
		self.held = nil
		return true
	}
	override func mouseDown(with e: NSEvent) { if !down(e, "left") { super.mouseDown(with: e) } }
	override func rightMouseDown(with e: NSEvent) { if !down(e, "right") { super.rightMouseDown(with: e) } }
	override func otherMouseDown(with e: NSEvent) { if !down(e, "middle") { super.otherMouseDown(with: e) } }
	override func mouseDragged(with e: NSEvent) { if !drag(e) { super.mouseDragged(with: e) } }
	override func rightMouseDragged(with e: NSEvent) { if !drag(e) { super.rightMouseDragged(with: e) } }
	override func otherMouseDragged(with e: NSEvent) { if !drag(e) { super.otherMouseDragged(with: e) } }
	override func mouseUp(with e: NSEvent) { if !up(e) { super.mouseUp(with: e) } }
	override func rightMouseUp(with e: NSEvent) { if !up(e) { super.rightMouseUp(with: e) } }
	override func otherMouseUp(with e: NSEvent) { if !up(e) { super.otherMouseUp(with: e) } }
	override func mouseMoved(with e: NSEvent) {
		if trackingMouse && !e.modifierFlags.contains(.shift) {
			pointer(e, "motion", "none")
		} else {
			super.mouseMoved(with: e)
		}
	}
	override func scrollWheel(with e: NSEvent) {
		guard (trackingMouse || alternateWheel) && !e.modifierFlags.contains(.shift) else {
			super.scrollWheel(with: e)
			return
		}
		wheel += e.scrollingDeltaY / (e.hasPreciseScrollingDeltas ? cell.height : 1)
		let rows = Int(wheel)
		wheel -= CGFloat(rows)
		if rows != 0 { pointer(e, "press", rows > 0 ? "wheelUp" : "wheelDown", min(10, abs(rows))) }
	}
	override func becomeFirstResponder() -> Bool {
		let ok = super.becomeFirstResponder()
		if ok, terminal, let report { send(report, route + 14) }
		return ok
	}
	private var confirming = false
	override func didChangeText() {
		super.didChangeText()
		if !terminal, !hasMarkedText(), let report { send(report, route + 10, string) }
	}
	override func keyDown(with event: NSEvent) {
		if !terminal, !hasMarkedText(), let report, [125, 126].contains(event.keyCode) {
			send(report, route + (event.keyCode == 125 ? 11 : 12))
			return
		}
		confirming = hasMarkedText()
		defer { confirming = false }
		guard terminal, !confirming, let report else {
			super.keyDown(with: event)
			return
		}
		if event.modifierFlags.contains(.command) {
			super.keyDown(with: event)
			return
		}
		let escape = "\u{1b}"
		let codes: [UInt16: String] = [
			36: "\r", 76: "\r", 51: "\u{7f}", 53: escape, 48: "\t", 123: escape + "[D", 124: escape + "[C",
			125: escape + "[B", 126: escape + "[A", 115: escape + "[H", 119: escape + "[F", 116: escape + "[5~",
			121: escape + "[6~", 117: escape + "[3~",
		]
		if let code = codes[event.keyCode] {
			send(report, route + 1, code)
		} else if event.modifierFlags.contains(.control), let text = event.characters {
			send(report, route + 1, text)
		} else {
			super.keyDown(with: event)
		}
	}
	override func insertText(_ value: Any, replacementRange range: NSRange) {
		guard terminal, let report else {
			super.insertText(value, replacementRange: range)
			return
		}
		let text = (value as? NSAttributedString)?.string ?? (value as? String ?? "")
		if hasMarkedText() {
			let marked = markedRange()
			unmarkText()
			textStorage?.replaceCharacters(in: marked, with: "")
		}
		if !text.isEmpty { send(report, route + 1, text) }
	}
	override func paste(_ sender: Any?) {
		guard terminal, let report else {
			super.paste(sender)
			return
		}
		if let text = NSPasteboard.general.string(forType: .string) { send(report, route + 2, text) }
	}
	override func cut(_ sender: Any?) { if terminal { copy(sender) } else { super.cut(sender) } }
	override func insertNewline(_ sender: Any?) {
		guard !confirming, !hasMarkedText(), let report else { return }
		if terminal { send(report, route + 1, "\r") } else { send(report, route + 3, string) }
	}
	override func cancelOperation(_ sender: Any?) {
		if hasMarkedText() { super.cancelOperation(sender) } else if let report { send(report, route + 4) }
	}
}

@MainActor
private final class Surface: NSScrollView {
	var style: TerminalStyle?
	let text = SurfaceText(frame: NSRect(x: 0, y: 0, width: 320, height: 32))
	var lastSize = ""
	override var acceptsFirstResponder: Bool { true }
	override func becomeFirstResponder() -> Bool {
		DispatchQueue.main.async { [weak self] in
			guard let self, let w = self.window, w.firstResponder === self else { return }
			w.makeFirstResponder(self.text)
		}
		return true
	}
	init(_ report: @escaping Report) {
		super.init(frame: text.frame)
		hasVerticalScroller = true
		autohidesScrollers = true
		scrollerStyle = .overlay
		drawsBackground = false
		text.report = report
		text.isRichText = false
		text.isVerticallyResizable = true
		text.isHorizontallyResizable = false
		text.autoresizingMask = [.width]
		text.textContainer?.widthTracksTextView = true
		text.textContainerInset = NSSize(width: 2, height: 4)
		text.isAutomaticQuoteSubstitutionEnabled = false
		text.isAutomaticDashSubstitutionEnabled = false
		text.isAutomaticTextReplacementEnabled = false
		text.isAutomaticSpellingCorrectionEnabled = false
		text.drawsBackground = false
		text.textColor = .labelColor
		documentView = text
	}
	required init?(coder: NSCoder) { nil }
	var exposed = false
	override func viewDidMoveToWindow() {
		super.viewDidMoveToWindow()
		updateAccessibility()
	}
	func updateAccessibility() {
		guard let window else { return }
		DispatchQueue.main.async { [weak self, weak window] in
			guard let self, let window else { return }
			let items = (window.accessibilityChildren() ?? []).filter { ($0 as? NSView) !== self }
			window.setAccessibilityChildren(self.exposed ? items + [self] : items)
		}
	}
	override func setFrameSize(_ size: NSSize) {
		super.setFrameSize(size)
		fit()
	}
	func fit() {
		guard text.terminal, bounds.width > 80, bounds.height > 60, let font = text.font, let report = text.report
		else { return }
		let width = ("M" as NSString).size(withAttributes: [.font: font]).width
		let line = text.layoutManager?.defaultLineHeight(for: font) ?? 18
		text.cell = NSSize(width: width, height: line)
		let dimensions = "\(max(16,Int((contentSize.width-16)/width))) \(max(4,Int((contentSize.height-10)/line)))"
		if lastSize != dimensions {
			lastSize = dimensions
			send(report, text.route + 5, dimensions)
		}
	}
	func configure(_ label: String, terminal: Bool, size: Int) {
		text.terminal = terminal
		if terminal {
			text.textContainer?.lineFragmentPadding = 0
			text.textContainer?.lineBreakMode = .byClipping
			text.textContainerInset = NSSize(width: 8, height: 5)
			text.updateTrackingAreas()
		}
		text.setAccessibilityLabel(label)
		text.font = terminal ? .monospacedSystemFont(ofSize: CGFloat(size), weight: .regular) : .systemFont(ofSize: 15)
		text.string = ""
		text.allowsUndo = false
		text.needsDisplay = true
		lastSize = ""
		fit()
	}
	func display(_ value: String, row: Int, column: Int) {
		guard text.terminal, !text.hasMarkedText() else { return }
		let selection = text.selectedRange()
		let old = text.string as NSString
		let keep =
			selection.length > 0 && NSMaxRange(selection) <= old.length && NSMaxRange(selection) <= value.utf16.count
			&& old.substring(with: selection) == (value as NSString).substring(with: selection)
		let follow = documentVisibleRect.maxY >= text.bounds.maxY - 20
		var full = value
		var index = full.utf16.count
		if row >= 0 && row < 10000 {
			var lines = full.components(separatedBy: "\n")
			while lines.count <= row { lines.append("") }
			let padding = min(1000, max(0, column - lines[row].utf16.count))
			lines[row] += String(repeating: " ", count: padding)
			index = lines.prefix(row).reduce(0) { $0 + $1.utf16.count + 1 } + min(column, lines[row].utf16.count)
			full = lines.joined(separator: "\n")
		}
		let base = text.font ?? .monospacedSystemFont(ofSize: 13, weight: .regular)
		let painted =
			style?.paint(full, base, backgroundColor)
			?? NSAttributedString(string: full, attributes: [.font: base, .foregroundColor: NSColor.labelColor])
		text.textStorage?.setAttributedString(painted)
		text.typingAttributes = [.font: base, .foregroundColor: NSColor.labelColor]
		text.firstRow = style?.offset ?? 0
		text.trackingMouse = style?.mouse ?? false
		text.alternateWheel = style?.arrows ?? false
		let range = keep ? selection : NSRange(location: index, length: 0)
		text.setSelectedRange(range)
		if follow && !keep {
			text.layoutManager?.ensureLayout(for: text.textContainer!)
			contentView.scroll(to: NSPoint(x: 0, y: max(0, text.bounds.height - contentSize.height)))
			reflectScrolledClipView(contentView)
		}
	}
}

/// Creates a retained terminal and search input surface.
@MainActor @_cdecl("am_surface")
public func surface(_ report: @escaping Report) -> UnsafeMutableRawPointer {
	Unmanaged.passRetained(Surface(report)).toOpaque()
}
/// Runs an input action or balances the retain after attachment.
@MainActor @_cdecl("am_surface_edit")
public func surfaceEdit(
	_ raw: UnsafeMutableRawPointer, _ action: Int32, _ bytes: UnsafePointer<UInt8>, _ n: Int, _ row: Int, _ column: Int
) -> Bool {
	let surface = Unmanaged<Surface>.fromOpaque(raw).takeUnretainedValue()
	let value = String(decoding: UnsafeBufferPointer(start: bytes, count: n), as: UTF8.self)
	switch action {
	case 0: Unmanaged<Surface>.fromOpaque(raw).release()
	case 11: surface.style = try? JSONDecoder().decode(TerminalStyle.self, from: Data(value.utf8))
	case 1, 2:
		surface.text.route = Int32(row) * 32
		surface.configure(value, terminal: action == 2, size: column)
	case 3: surface.display(value, row: row, column: column)
	case 4: return surface.text.hasMarkedText()
	case 5: surface.text.insertNewline(nil)
	case 6:
		surface.text.font = .monospacedSystemFont(ofSize: CGFloat(column), weight: .regular)
		surface.fit()
	case 7:
		surface.text.string = value
		surface.text.selectAll(nil)
	case 8: return surface.window?.firstResponder === surface.text
	case 10:
		if surface.exposed != (row != 0) {
			surface.exposed = row != 0
			surface.updateAccessibility()
		}
		surface.drawsBackground = true
		surface.backgroundColor = panelColor(column)
	case 9: surface.text.insertText(value, replacementRange: surface.text.selectedRange())
	default: return false
	}
	return true
}

@MainActor
private final class PreviewPanel: NSPanel {
	override func cancelOperation(_ sender: Any?) { sheetParent?.endSheet(self) }
	override func performClose(_ sender: Any?) { cancelOperation(sender) }
}

@MainActor
enum LocalAction {
	static func checked(_ url: URL) throws -> URL {
		let fm = FileManager.default
		let properties = try url.resourceValues(forKeys: [.isSymbolicLinkKey, .fileResourceIdentifierKey])
		guard url.isFileURL, !url.lastPathComponent.isEmpty, url.path != "/", properties.isSymbolicLink == false,
			fm.fileExists(atPath: url.path), url.resolvingSymlinksInPath().path == url.standardizedFileURL.path
		else { throw CocoaError(.fileReadNoPermission) }
		return url
	}
	static func write(_ bytes: Data, to url: URL, previous: Data?) throws {
		if let previous {
			guard try Data(contentsOf: checked(url)) == previous else { throw CocoaError(.fileWriteFileExists) }
			try bytes.write(to: url, options: .atomic)
		} else {
			_ = try checked(url.deletingLastPathComponent())
			try bytes.write(to: url, options: .withoutOverwriting)
		}
	}
	@discardableResult static func trash(_ source: URL) throws -> URL? {
		var result: NSURL?
		try FileManager.default.trashItem(at: checked(source), resultingItemURL: &result)
		return result as URL?
	}
	static func rename(_ source: URL, to name: String) throws {
		guard !name.isEmpty, name != ".", name != "..", !name.contains("/"), !name.contains("\0") else {
			throw CocoaError(.fileWriteInvalidFileName)
		}
		let target = source.deletingLastPathComponent().appendingPathComponent(name)
		try FileManager.default.moveItem(at: checked(source), to: target)
	}
	static func preview(_ source: URL, in window: NSWindow) throws {
		let rect = NSRect(
			x: 0, y: 0, width: min(740, window.frame.width - 48), height: min(540, window.frame.height - 96))
		guard let view = QLPreviewView(frame: rect, style: .normal) else { throw CocoaError(.featureUnsupported) }
		let panel = PreviewPanel(
			contentRect: rect, styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
		panel.isReleasedWhenClosed = false
		panel.title = source.lastPathComponent
		panel.contentView = view
		view.previewItem = source as NSURL
		window.beginSheet(panel) { _ in view.close() }
	}
}

@MainActor
extension Composer {
	func operation(_ action: String, path: String, title: String, report: @escaping Report) throws {
		guard let window, window.attachedSheet == nil else { throw CocoaError(.featureUnsupported) }
		if action == "grant" || action == "make" || action == "compatible" {
			try RequestForm.present(in: window, action: action, spec: path, title: title, report: report)
			return
		}
		let source = URL(fileURLWithPath: path)
		if action == "quicklook" {
			try LocalAction.preview(LocalAction.checked(source), in: window)
			return
		}
		if action == "reveal" {
			NSWorkspace.shared.activateFileViewerSelecting([try LocalAction.checked(source)])
			return
		}
		let alert = NSAlert()
		alert.messageText = title
		let field: NSTextField =
			["secret", "code"].contains(action) ? NSSecureTextField(frame: .zero) : NSTextField(frame: .zero)
		field.frame = NSRect(x: 0, y: 0, width: 300, height: 26)
		field.setAccessibilityLabel(title)
		var original: Data?
		let editor = NSTextView()
		var label = "确定"
		switch action {
		case "secret":
			label = "继续"
			field.placeholderString = "API 密钥"
		case "code", "logintext": label = "继续"
		case "trash":
			label = "移入废纸篓"
			_ = try LocalAction.checked(source)
		case "forceend": label = "结束进程"
		case "renamefile":
			field.stringValue = source.lastPathComponent
			label = "重命名"
		case "rename", "renameterm":
			field.stringValue = path
			label = "重命名"
		case "answer": label = "发送回复"
		case "mkdir": label = "创建文件夹"
		case "filename": label = "创建文件"
		case "newfile", "editfile":
			label = "保存"
			if action == "editfile" {
				let url = try LocalAction.checked(source)
				guard let bytes = try url.resourceValues(forKeys: [.fileSizeKey]).fileSize, bytes <= 1_048_576 else {
					throw CocoaError(.fileReadTooLarge)
				}
				let data = try Data(contentsOf: url)
				guard let content = String(data: data, encoding: .utf8) else {
					throw CocoaError(.fileReadInapplicableStringEncoding)
				}
				original = data
				editor.string = content
			}
			let scroll = NSScrollView(
				frame: NSRect(
					x: 0, y: 0, width: min(610, window.frame.width - 112),
					height: min(400, max(90, window.frame.height - 210))))
			scroll.hasVerticalScroller = true
			scroll.autohidesScrollers = true
			editor.isRichText = false
			editor.allowsUndo = true
			editor.isAutomaticDashSubstitutionEnabled = false
			editor.isAutomaticQuoteSubstitutionEnabled = false
			editor.isAutomaticTextReplacementEnabled = false
			editor.font = .monospacedSystemFont(ofSize: 14, weight: .regular)
			editor.setAccessibilityLabel(title)
			editor.frame = scroll.contentView.bounds
			editor.isVerticallyResizable = true
			editor.autoresizingMask = [.width]
			editor.textContainer?.widthTracksTextView = true
			scroll.documentView = editor
			alert.accessoryView = scroll
			alert.window.initialFirstResponder = editor
		default: throw CocoaError(.featureUnsupported)
		}
		if !["trash", "forceend", "editfile", "newfile"].contains(action) {
			alert.accessoryView = field
			alert.window.initialFirstResponder = field
		}
		let confirm = alert.addButton(withTitle: label)
		let cancel = alert.addButton(withTitle: "取消")
		if ["trash", "forceend"].contains(action) {
			confirm.keyEquivalent = ""
			cancel.keyEquivalent = "\r"
		}
		let previous = original
		alert.beginSheetModal(for: window) { answer in
			guard answer == .alertFirstButtonReturn else {
				send(report, 7)
				return
			}
			do {
				switch action {
				case "trash": try LocalAction.trash(source)
				case "renamefile": try LocalAction.rename(source, to: field.stringValue)
				case "editfile", "newfile":
					try LocalAction.write(Data(editor.string.utf8), to: source, previous: previous)
				default:
					send(report, 6, field.stringValue)
					field.stringValue = ""
					return
				}
				send(report, 8)
			} catch { send(report, 9, action == "editfile" ? editor.string : "") }
		}
	}
}

/// Presents a local file action or prompt from the workspace.
@MainActor @_cdecl("am_operation")
public func operation(
	_ raw: UnsafeMutableRawPointer, _ bytes: UnsafePointer<UInt8>, _ n: Int, _ report: @escaping Report
) {
	guard let parts = try? JSONDecoder().decode([String].self, from: Data(bytes: bytes, count: n)), parts.count == 3
	else { return }
	let composer = Unmanaged<Composer>.fromOpaque(raw).takeUnretainedValue()
	do { try composer.operation(parts[0], path: parts[1], title: parts[2], report: report) } catch { send(report, 9) }
}
