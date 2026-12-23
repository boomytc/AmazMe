import AppKit
import Quartz
import WebKit

/// Installed only for a local socket connection.
///
/// Only the open panel returns a path to the calling document. Save destinations stay in AppKit.
@MainActor
final class LocalFiles: NSObject, WKScriptMessageHandlerWithReply {
	enum Action: String { case folder, file, preview, reveal, save }
	struct Request {
		let action: Action
		let url: URL?

		init?(_ body: Any) {
			guard let fields = body as? [String: String], let kind = fields["action"],
				let action = Action(rawValue: kind), fields.keys.allSatisfy({ $0 == "action" || $0 == "path" })
			else { return nil }
			self.action = action
			if let path = fields["path"] {
				guard path.hasPrefix("/"), !path.hasPrefix("//"), path.utf8.count <= 4096,
					!path.utf8.contains(0)
				else { return nil }
				url = URL(filePath: path, directoryHint: .inferFromPath)
			} else {
				guard action == .folder || action == .file else { return nil }
				url = nil
			}
		}
	}

	private weak var dialogs: PageDialogs?
	private var busy = false
	static func install(on controller: WKUserContentController, route: Pi.Route?, dialogs: PageDialogs) {
		if case .socket = route {
			controller.addScriptMessageHandler(
				LocalFiles(dialogs: dialogs), contentWorld: .page, name: "amazmeFiles")
		}
	}
	private init(dialogs: PageDialogs) { self.dialogs = dialogs }

	func userContentController(
		_ userContentController: WKUserContentController, didReceive message: WKScriptMessage,
		replyHandler: @escaping @MainActor @Sendable (Any?, String?) -> Void
	) {
		let frame = message.frameInfo
		guard let dialogs, let window = dialogs.window,
			HostBridge.accepts(
				isMainFrame: frame.isMainFrame, origin: Origin(frame.securityOrigin), from: dialogs.piOrigin),
			message.webView?.window === window, window.isKeyWindow, !busy, window.attachedSheet == nil,
			let request = Request(message.body)
		else { return replyHandler(NSNull(), nil) }
		busy = true
		Task { @MainActor [document = dialogs.document] in
			defer { self.busy = false }
			let result = await self.perform(request, window: window, dialogs: dialogs, document: document)
			replyHandler(result, nil)
		}
	}

	private func perform(_ request: Request, window: NSWindow, dialogs: PageDialogs, document: UUID) async -> Any {
		func current() -> Bool { dialogs.window === window && dialogs.document == document }
		guard current(), window.isKeyWindow else { return NSNull() }
		if request.action == .folder || request.action == .file {
			let panel = Self.picker(folder: request.action == .folder, start: request.url)
			let answer = await dialogs.opened(panel, on: window) { await panel.beginSheetModal(for: window) }
			guard current(), answer == .OK, let url = panel.url, url.isFileURL else { return NSNull() }
			return url.path(percentEncoded: false)
		}
		guard let source = request.url else { return NSNull() }
		do {
			switch request.action {
			case .reveal:
				NSWorkspace.shared.activateFileViewerSelecting([source])
			case .preview:
				try await preview(source, window: window, dialogs: dialogs)
			case .save:
				let panel = NSSavePanel()
				panel.nameFieldStringValue = source.lastPathComponent
				panel.message = source.path(percentEncoded: false)
				panel.canCreateDirectories = true
				let answer = await dialogs.opened(panel, on: window) { await panel.beginSheetModal(for: window) }
				guard current(), answer == .OK, let destination = panel.url else { return NSNull() }
				try await Self.save(source, to: destination)
			default: break
			}
		} catch {
			if current() { _ = await dialogs.sheet(NSAlert(error: error)) }
		}
		return NSNull()
	}

	static func picker(folder: Bool, start: URL?) -> NSOpenPanel {
		let panel = NSOpenPanel()
		panel.canChooseDirectories = folder
		panel.canChooseFiles = !folder
		panel.allowsMultipleSelection = false
		panel.canCreateDirectories = folder
		if let start { panel.directoryURL = start }
		return panel
	}

	private func preview(_ source: URL, window: NSWindow, dialogs: PageDialogs) async throws {
		let rect = NSRect(
			x: 0, y: 0, width: min(740, max(320, window.frame.width - 64)),
			height: min(540, max(200, window.frame.height - 120)))
		guard let view = QLPreviewView(frame: rect, style: .normal) else { throw CocoaError(.featureUnsupported) }
		defer { view.close() }
		let panel = PreviewPanel(
			contentRect: rect, styleMask: [.titled, .closable, .resizable], backing: .buffered, defer: false)
		panel.isReleasedWhenClosed = false
		panel.title = source.lastPathComponent
		panel.contentView = view
		view.previewItem = source as NSURL
		_ = await dialogs.opened(panel, on: window) { await window.beginSheet(panel) }
	}

	/// Stage a complete copy on the destination volume before replacing an existing file.
	@concurrent static func save(_ source: URL, to destination: URL) async throws {
		let fm = FileManager.default
		let keys: Set<URLResourceKey> = [.isRegularFileKey, .isSymbolicLinkKey]
		let info = try source.resourceValues(forKeys: keys)
		guard info.isRegularFile == true, info.isSymbolicLink != true else {
			throw CocoaError(.fileReadUnknown)
		}
		if source.standardizedFileURL == destination.standardizedFileURL { return }
		let replacing = fm.fileExists(atPath: destination.path)
		let directory = try fm.url(
			for: .itemReplacementDirectory, in: .userDomainMask, appropriateFor: destination, create: true)
		defer { try? fm.removeItem(at: directory) }
		let copy = directory.appending(path: "copy")
		try fm.copyItem(at: source, to: copy)
		guard try copy.resourceValues(forKeys: keys).isRegularFile == true else { throw CocoaError(.fileReadUnknown) }
		if replacing {
			let prior = try destination.resourceValues(forKeys: keys)
			guard prior.isRegularFile == true, prior.isSymbolicLink != true else {
				throw CocoaError(.fileWriteFileExists)
			}
			_ = try fm.replaceItemAt(destination, withItemAt: copy, options: .usingNewMetadataOnly)
		} else {
			try fm.moveItem(at: copy, to: destination)
		}
	}

}

@MainActor
private final class PreviewPanel: NSPanel {
	override func cancelOperation(_ sender: Any?) { sheetParent?.endSheet(self) }
	override func performClose(_ sender: Any?) { cancelOperation(sender) }
	override func performKeyEquivalent(with event: NSEvent) -> Bool {
		if event.type == .keyDown, event.modifierFlags.intersection([.command, .control, .option, .shift]).isEmpty,
			event.keyCode == 49 || event.keyCode == 53
		{
			cancelOperation(nil)
			return true
		}
		return super.performKeyEquivalent(with: event)
	}
}
