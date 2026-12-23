import AppKit
import WebKit

extension Bundle { static var module: Bundle { .main } }

@MainActor
final class Workspace: WKWebView, WKNavigationDelegate, WKUIDelegate, @MainActor PageSignIn.Evaluator {
	let document: Document
	private let dialogs = PageDialogs()
	private let channel = CommandChannel(dataDirectory: Pi.dataDirectory(of: Pi.defaultName, home: .homeDirectory))
	private var origin: URL?
	private var login: Task<Void, Never>?
	private let mode: Int32
	private var trustedPage = false
	private var started = false
	let signal: @convention(c) (Int32) -> Void

	init(mode: Int32, signal: @escaping @convention(c) (Int32) -> Void) {
		self.signal = signal
		self.document = Document(signal)
		self.mode = mode
		let config = WKWebViewConfiguration()
		if mode != 0 { config.websiteDataStore = .nonPersistent() }
		if mode == 0 || mode == 3 { document.install(on: config.userContentController) }
		if mode == 0 {
			LocalFiles.install(
				on: config.userContentController, route: .socket(dataDirectory: channel.dataDirectory), dialogs: dialogs
			)
		}
		super.init(frame: .zero, configuration: config)
		navigationDelegate = self
		uiDelegate = self
		setAccessibilityLabel("AmazMe 工作台")
	}
	required init?(coder: NSCoder) { nil }

	override func viewDidMoveToWindow() {
		super.viewDidMoveToWindow()
		dialogs.window = trustedPage ? window : nil
		guard let window else {
			login?.cancel()
			return
		}
		window.title = "AmazMe"
		guard !started else { return }
		started = true
		DispatchQueue.main.async { self.begin() }
	}

	private func begin() {
		if let window, let root = window.contentView {
			// AccessKit owns the content view's AX children. Expose the native
			// web subtree alongside it, keeping the standard title bar controls.
			root.setAccessibilityRole(.group)
			root.setAccessibilityLabel("窗口操作")
			_ = root.accessibilityChildren()
			let chrome = [NSWindow.ButtonType.closeButton, .miniaturizeButton, .zoomButton].compactMap {
				window.standardWindowButton($0)
			}
			window.setAccessibilityChildren([root, self] + chrome)
		}
		if mode == 0 {
			connect()
			return
		}
		if mode == 3 {
			verify()
			return
		}
		let work = Workload("GPUI", mode == 1 ? "light" : "dark")
		work.hostReady()
		configuration.userContentController.add(work, name: "benchmark")
		guard let dir = Bundle.main.resourceURL, let html = try? work.html(in: dir) else { exit(9) }
		loadHTMLString(html, baseURL: nil)
	}

	func connect() {
		guard mode == 0 else { return }
		login?.cancel()
		stopLoading()
		disarm()
		origin = nil
		login = Task {
			do {
				let server = try await channel.origin()
				try Task.checkCancellation()
				guard server.port != 8799 else { return unavailable() }
				origin = server
				load(URLRequest(url: PageRoute.signInDocument(on: server)))
			} catch { if !Task.isCancelled { unavailable() } }
		}
	}

	private func disarm() {
		trustedPage = false
		document.composing = false
		dialogs.cancelOpen()
		dialogs.window = nil
		dialogs.origin = nil
	}

	private func unavailable() {
		login?.cancel()
		disarm()
		origin = nil
		loadHTMLString(
			"""
			<!doctype html><html lang="zh-Hans"><meta charset=utf-8><meta name=color-scheme content="light dark">
			<main style="text-align:center;margin:22vh auto;font:16px system-ui"><h2>暂时无法连接 AmazMe</h2>
			请在“视图”中选择“重新连接”。</main></html>
			""", baseURL: nil)
	}

	@MainActor func evaluate(_ script: String, arguments: sending [String: Any]) async throws -> Any? {
		try await callAsyncJavaScript(script, arguments: arguments, in: nil, contentWorld: .page)
	}

	func webView(
		_ webView: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters,
		initiatedByFrame frame: WKFrameInfo
	) async -> [URL]? {
		guard let window = dialogs.window, window.isKeyWindow, window.attachedSheet == nil,
			HostBridge.accepts(
				isMainFrame: frame.isMainFrame, origin: Origin(frame.securityOrigin), from: dialogs.piOrigin)
		else { return nil }
		let document = dialogs.document
		let panel = NSOpenPanel()
		panel.allowsMultipleSelection = parameters.allowsMultipleSelection
		panel.canChooseDirectories = parameters.allowsDirectories
		let result = await dialogs.opened(panel, on: window) { await panel.beginSheetModal(for: window) }
		return result == .OK && document == dialogs.document ? panel.urls : nil
	}

	func webView(_ webView: WKWebView, decidePolicyFor action: WKNavigationAction) async -> WKNavigationActionPolicy {
		guard let destination = action.request.url, let frame = action.targetFrame else { return .cancel }
		if !frame.isMainFrame { return .allow }
		if origin == nil && destination.absoluteString == "about:blank" { return .allow }
		return PageRoute.sameOrigin(destination, origin) ? .allow : .cancel
	}

	func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) {
		disarm()
		if let url, let origin, PageRoute.isPage(url, of: origin) {
			trustedPage = true
			dialogs.origin = origin
			dialogs.window = window
		}
	}

	func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
		if mode == 3 {
			Task { do { try await checkInput() } catch { exit(17) } }
			return
		}
		guard let origin, let url, PageRoute.isSignInDocument(url, of: origin) else { return }
		login?.cancel()
		login = Task {
			let kept = await PageSignIn.checkKept(on: origin, in: self)
			guard !Task.isCancelled else { return }
			switch kept {
			case .valid: break
			case .failed: return unavailable()
			case .none, .refused:
				do {
					let link = try await channel.ownerLink(for: origin)
					try Task.checkCancellation()
					let result = await PageSignIn.redeem(link, on: origin, in: self)
					guard !Task.isCancelled else { return }
					guard case .kept = result else { return unavailable() }
				} catch {
					if !Task.isCancelled { unavailable() }
					return
				}
			}
			load(URLRequest(url: PageRoute.address(of: "/?app=pi.coding.app", on: origin)))
		}
	}

	func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
		if (error as NSError).code != NSURLErrorCancelled && origin != nil { unavailable() }
	}
	func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
		self.webView(webView, didFailProvisionalNavigation: navigation, withError: error)
	}
	func webViewWebContentProcessDidTerminate(_ webView: WKWebView) { unavailable() }
}

/// Creates a retained workspace for the single GPUI window.
@MainActor @_cdecl("amazme_create")
public func create(_ mode: Int32, _ signal: @escaping @convention(c) (Int32) -> Void) -> UnsafeMutableRawPointer {
	Unmanaged.passRetained(Workspace(mode: mode, signal: signal)).toOpaque()
}

/// Balances the initial retain after GPUI attaches the view.
@MainActor @_cdecl("amazme_release")
public func releaseWorkspace(_ pointer: UnsafeMutableRawPointer) {
	Unmanaged<Workspace>.fromOpaque(pointer).release()
}

/// Keeps the input method in charge until it finishes its marked text.
@MainActor @_cdecl("amazme_composing")
public func composing(_ pointer: UnsafeMutableRawPointer) -> Bool {
	let view = Unmanaged<Workspace>.fromOpaque(pointer).takeUnretainedValue()
	return view.document.composing || ((view.window?.firstResponder as? NSTextInputClient)?.hasMarkedText() ?? false)
}

/// Applies a command to an attached workspace on the main thread.
@MainActor @_cdecl("amazme_command")
public func command(_ pointer: UnsafeMutableRawPointer, _ action: Int32) {
	let view = Unmanaged<Workspace>.fromOpaque(pointer).takeUnretainedValue()
	switch action {
	case 7: view.undoManager?.undo()
	case 8: view.undoManager?.redo()
	case 5: view.evaluateJavaScript("window.remember?.()", in: nil, in: Document.world, completionHandler: nil)
	case 6: view.evaluateJavaScript("window.restore?.()", in: nil, in: Document.world, completionHandler: nil)
	case 12: Task { do { try await view.commitMarked() } catch { exit(21) } }
	case 13...17: view.checkToolbar(focus: Int(action - 13))
	case 11: Task { do { try await view.checkRich() } catch { exit(20) } }
	case 10: Task { do { try await view.checkReturn() } catch { exit(18) } }
	case 1: view.connect()
	case 2: view.pageZoom = min(2, view.pageZoom + 0.1)
	case 3: view.pageZoom = max(0.5, view.pageZoom - 0.1)
	case 4: view.pageZoom = 1
	default: break
	}
}
