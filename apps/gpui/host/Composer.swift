import AppKit
import UniformTypeIdentifiers

func panelColor(_ rgb: Int) -> NSColor {
	NSColor(
		srgbRed: CGFloat((rgb >> 16) & 255) / 255, green: CGFloat((rgb >> 8) & 255) / 255,
		blue: CGFloat(rgb & 255) / 255, alpha: 1)
}

/// The input method and VoiceOver interact with a real multiline macOS text view.
///
/// The enclosing window, commands and layout belong to GPUI.
@MainActor
final class Editor: NSTextView {
	var notify: (@convention(c) (Int32) -> Void)?
	private let history = UndoManager()
	override var undoManager: UndoManager? { history }
	private var confirming = false
	private var lastCommit = -Double.infinity
	private var returning = false

	override func draw(_ dirtyRect: NSRect) {
		super.draw(dirtyRect)
		guard string.isEmpty else { return }
		let label = "给 AmazMe 发消息…" as NSString
		label.draw(
			at: NSPoint(x: textContainerInset.width, y: textContainerInset.height),
			withAttributes: [
				.font: font ?? NSFont.systemFont(ofSize: 15), .foregroundColor: NSColor.secondaryLabelColor,
			])
	}
	private var lastLines = 0
	func measure() {
		guard let container = textContainer, let layout = layoutManager, bounds.width > 10 else { return }
		layout.ensureLayout(for: container)
		let height = layout.usedRect(for: container).height
		let line = layout.defaultLineHeight(for: font ?? NSFont.systemFont(ofSize: 16))
		let lines = max(1, min(5, Int((height / line).rounded()) + (string.hasSuffix("\n") ? 1 : 0)))
		if lastLines != lines {
			lastLines = lines
			notify?(Int32(100 + lines))
		}
	}
	override func setFrameSize(_ size: NSSize) {
		let changed = frame.width != size.width
		super.setFrameSize(size)
		if changed { DispatchQueue.main.async { [weak self] in self?.measure() } }
	}
	override func didChangeText() {
		super.didChangeText()
		needsDisplay = true
		notify?(1)
		measure()
	}
	override func insertText(_ string: Any, replacementRange: NSRange) {
		if hasMarkedText() { lastCommit = ProcessInfo.processInfo.systemUptime }
		super.insertText(string, replacementRange: replacementRange)
	}
	override func keyDown(with event: NSEvent) {
		guard [36, 76].contains(event.keyCode) else {
			super.keyDown(with: event)
			return
		}
		if event.isARepeat || returning { return }
		returning = true
		confirming = hasMarkedText()
		defer { confirming = false }
		if event.modifierFlags.contains(.shift) && !confirming {
			super.insertNewline(nil)
		} else {
			super.keyDown(with: event)
		}
	}
	override func keyUp(with event: NSEvent) {
		if [36, 76].contains(event.keyCode) {
			returning = false
			lastCommit = -Double.infinity
		}
		super.keyUp(with: event)
	}
	override func resignFirstResponder() -> Bool {
		returning = false
		return super.resignFirstResponder()
	}
	override func insertNewline(_ sender: Any?) {
		guard !confirming, !hasMarkedText(), ProcessInfo.processInfo.systemUptime - lastCommit > 0.04 else { return }
		notify?(2)
	}
	override func cancelOperation(_ sender: Any?) {
		if hasMarkedText() { super.cancelOperation(sender) } else { notify?(3) }
	}
}

@MainActor
final class Composer: NSScrollView {
	let editor = Editor(frame: NSRect(x: 0, y: 0, width: 390, height: 40))
	override var acceptsFirstResponder: Bool { true }
	override func becomeFirstResponder() -> Bool {
		DispatchQueue.main.async { [weak self] in
			guard let self, let window = self.window, window.firstResponder === self else { return }
			window.makeFirstResponder(self.editor)
		}
		return true
	}
	init(_ signal: @escaping @convention(c) (Int32) -> Void) {
		super.init(frame: editor.frame)
		drawsBackground = false
		hasVerticalScroller = true
		autohidesScrollers = true
		scrollerStyle = .overlay
		borderType = .noBorder
		editor.notify = signal
		editor.isRichText = false
		editor.allowsUndo = true
		editor.isAutomaticQuoteSubstitutionEnabled = false
		editor.isAutomaticDashSubstitutionEnabled = false
		editor.isAutomaticTextReplacementEnabled = false
		editor.isAutomaticSpellingCorrectionEnabled = false
		editor.isVerticallyResizable = true
		editor.isHorizontallyResizable = false
		editor.autoresizingMask = [.width]
		editor.textContainer?.widthTracksTextView = true
		editor.textContainer?.containerSize = NSSize(width: 390, height: CGFloat.greatestFiniteMagnitude)
		editor.textContainer?.lineFragmentPadding = 0
		editor.textContainerInset = NSSize(width: 1, height: 4)
		editor.font = .systemFont(ofSize: 16)
		editor.textColor = .labelColor
		editor.drawsBackground = false
		editor.setAccessibilityLabel("消息")
		documentView = editor
	}
	required init?(coder: NSCoder) { nil }
	var exposed = true
	override func viewDidMoveToWindow() {
		super.viewDidMoveToWindow()
		updateAccessibility()
	}
	func updateAccessibility() {
		guard let window else { return }
		DispatchQueue.main.async { [weak self, weak window] in
			guard let self, let window, let root = window.contentView else { return }
			window.title = "AmazMe"
			root.setAccessibilityRole(.group)
			root.setAccessibilityLabel("工作台")
			_ = root.accessibilityChildren()
			let chrome = [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton].compactMap {
				window.standardWindowButton($0)
			}
			let other = (window.accessibilityChildren() ?? []).compactMap { $0 as? NSScrollView }.filter { $0 !== self }
			var children: [NSView] = [root]
			if self.exposed { children.append(self) }
			window.setAccessibilityChildren(children + other + chrome)
		}
	}
	func replace(_ value: String, range: NSRange) {
		editor.undoManager?.removeAllActions()
		editor.breakUndoCoalescing()
		editor.string = value
		let n = value.utf16.count
		let start = min(n, range.location)
		let safe = NSRange(location: start, length: min(n - start, range.length))
		editor.setSelectedRange(safe)
		editor.scrollRangeToVisible(safe)
		editor.measure()
		editor.needsDisplay = true
	}
	func chooseFiles() {
		guard let window, window.attachedSheet == nil else { return }
		let panel = NSOpenPanel()
		panel.allowsMultipleSelection = true
		panel.prompt = "添加附件"
		panel.beginSheetModal(for: window) { [weak self] response in
			guard let self, response == .OK,
				let data = try? JSONEncoder().encode(
					panel.urls.map { $0.resolvingSymlinksInPath().path(percentEncoded: false) })
			else { return }
			self.chosenFolder = String(decoding: data, as: UTF8.self)
			self.editor.notify?(7)
		}
	}
	func attach() {
		guard let window, window.attachedSheet == nil else { return }
		let panel = NSOpenPanel()
		panel.allowedContentTypes = [.text, .json, .sourceCode]
		panel.beginSheetModal(for: window) { [weak self] answer in
			guard let self, answer == .OK, let url = panel.url else { return }
			guard let bytes = try? url.resourceValues(forKeys: [.fileSizeKey]).fileSize, bytes <= 512000,
				let value = try? String(contentsOf: url, encoding: .utf8)
			else {
				self.editor.notify?(4)
				return
			}
			self.editor.insertText(
				"\n\(url.lastPathComponent)\n\(value)\n", replacementRange: self.editor.selectedRange())
			window.makeFirstResponder(self.editor)
		}
	}
	var chosenFolder = ""
	func createProject() {
		guard let window, window.attachedSheet == nil else { return }
		let panel = NSOpenPanel()
		panel.canChooseFiles = false
		panel.canChooseDirectories = true
		panel.prompt = "创建项目"
		panel.beginSheetModal(for: window) { [weak self] answer in
			guard let self, answer == .OK, let url = panel.url else { return }
			self.chosenFolder = url.path(percentEncoded: false)
			self.editor.notify?(6)
		}
	}
	func save(_ text: String) {
		guard let window, window.attachedSheet == nil else { return }
		let panel = NSSavePanel()
		panel.nameFieldStringValue = "文稿.md"
		panel.beginSheetModal(for: window) { [weak self] answer in
			guard answer == .OK, let url = panel.url else { return }
			do { try text.write(to: url, atomically: true, encoding: .utf8) } catch { self?.editor.notify?(5) }
		}
	}
}

@MainActor private func composer(_ pointer: UnsafeMutableRawPointer) -> Composer {
	Unmanaged<Composer>.fromOpaque(pointer).takeUnretainedValue()
}

/// Creates an input surface with a single retain for the caller to balance.
@MainActor @_cdecl("am_create")
public func create(_ signal: @escaping @convention(c) (Int32) -> Void) -> UnsafeMutableRawPointer {
	Unmanaged.passRetained(Composer(signal)).toOpaque()
}
/// Balances the initial retain after GPUI takes ownership.
@MainActor @_cdecl("am_release")
public func releaseComposer(_ pointer: UnsafeMutableRawPointer) {
	Unmanaged<Composer>.fromOpaque(pointer).release()
}
/// Copies the current editor state into the caller during the callback.
@MainActor @_cdecl("am_read")
public func readComposer(
	_ pointer: UnsafeMutableRawPointer, _ folder: Bool, _ context: UnsafeMutableRawPointer,
	_ receive: @convention(c) (UnsafeMutableRawPointer, UnsafePointer<UInt8>, Int, Int, Int) -> Void
) {
	let view = composer(pointer).editor
	let range = view.selectedRange()
	let data = (folder ? composer(pointer).chosenFolder : view.string).utf8CString
	data.withUnsafeBytes {
		receive(
			context, $0.baseAddress!.assumingMemoryBound(to: UInt8.self), $0.count - 1, range.location, range.length)
	}
}
/// Runs a local editor or system panel action requested by the user.
@MainActor @_cdecl("am_edit")
public func edit(
	_ pointer: UnsafeMutableRawPointer, _ command: Int32, _ bytes: UnsafePointer<UInt8>, _ count: Int, _ start: Int,
	_ length: Int
) -> Bool {
	let view = composer(pointer)
	let text = String(decoding: UnsafeBufferPointer(start: bytes, count: count), as: UTF8.self)
	switch command {
	case 0: view.replace(text, range: NSRange(location: start, length: length))
	case 1: return view.editor.hasMarkedText()
	case 2: view.attach()
	case 3: view.save(text)
	case 4: view.editor.undoManager?.undo()
	case 5: view.editor.undoManager?.redo()
	case 6: return NSWorkspace.shared.accessibilityDisplayShouldReduceMotion
	case 7: return view.window?.firstResponder === view.editor
	case 8:
		view.editor.setMarkedText(
			"zhong", selectedRange: NSRange(location: 5, length: 0), replacementRange: view.editor.selectedRange())
	case 11:
		guard let w = view.window, let root = w.contentView, let children = w.accessibilityChildren(),
			children.contains(where: { ($0 as? NSView) === view }),
			view.editor.accessibilityLabel() == "消息", w.frame.contains(view.editor.accessibilityFrame())
		else { return false }
		var buttons = Set<String>()
		func visit(_ item: NSObject) {
			if item.value(forKey: "accessibilityRole") as? String == "AXButton",
				let title = item.value(forKey: "accessibilityTitle") as? String
			{
				buttons.insert(title)
			}
			for child in item.value(forKey: "accessibilityChildren") as? [NSObject] ?? [] { visit(child) }
		}
		for child in root.accessibilityChildren() as? [NSObject] ?? [] { visit(child) }
		return buttons.isSuperset(of: ["后退", "前进", "发送消息", "另存为", "固定", "首页", "添加视图"])
	case 15: view.chooseFiles()
	case 14:
		if view.exposed != (length != 0) {
			view.exposed = length != 0
			view.updateAccessibility()
		}
		view.drawsBackground = true
		view.backgroundColor = panelColor(start)
	case 13: view.editor.insertText(text, replacementRange: view.editor.selectedRange())
	case 12:
		view.window?.appearance =
			start == 1 ? NSAppearance(named: .aqua) : start == 2 ? NSAppearance(named: .darkAqua) : nil
		view.editor.font = .systemFont(ofSize: CGFloat(length))
		view.editor.measure()
	case 10: view.createProject()
	case 9: view.editor.insertText("中文", replacementRange: NSRange(location: NSNotFound, length: 0))
	default: return false
	}
	return true
}
