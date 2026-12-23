import AppKit
import WebKit

// PiKit's strings live in the app bundle outside SwiftPM.
extension Bundle { static var module: Bundle { .main } }

// WebKit is the plugin surface. Never accept a URL, file path, script or credential from the GPUI side.
@MainActor
final class PluginPage: NSView, WKNavigationDelegate, WKUIDelegate {
	let web: WKWebView
	let channel: CommandChannel
	let report: @convention(c) (Int32) -> Void
	private var origin: URL?
	private let dialogs = PageDialogs()
	private let downloads = Downloads()
	private var signedIn = false { didSet { dialogs.origin = signedIn ? origin : nil } }
	private var sequence = 0

	private var tracking: NSTrackingArea?
	private lazy var pointer = PagePointer { [weak self] at, ask in self?.send(.pointer(ask: ask, at: at)) }
	private let headerHeight: CGFloat
	private let controlsWidth: CGFloat
	private var areas: SafeAreas {
		.measured(
			viewport: bounds.size, bar: CGRect(x: 0, y: 0, width: bounds.width, height: headerHeight),
			buttons: CGRect(x: 0, y: 0, width: 90, height: headerHeight), shown: 1,
			controls: [.init(id: "navigation", rect: CGRect(x: 95, y: 7, width: controlsWidth - 95, height: 37))],
			trailing: [], leading: .left)
	}
	override var isFlipped: Bool { true }
	override func updateTrackingAreas() {
		super.updateTrackingAreas()
		if let tracking { removeTrackingArea(tracking) }
		let zone = NSTrackingArea(
			rect: CGRect(x: controlsWidth, y: 0, width: max(0, bounds.width - controlsWidth), height: headerHeight),
			options: [.mouseMoved, .mouseEnteredAndExited, .activeInKeyWindow], owner: self, userInfo: nil)
		tracking = zone
		addTrackingArea(zone)
	}
	override func mouseMoved(with event: NSEvent) {
		if ready { pointer.give(convert(event.locationInWindow, from: nil)) }
	}
	override func mouseExited(with event: NSEvent) { if ready { pointer.give(nil) } }
	override func hitTest(_ point: NSPoint) -> NSView? {
		let local = convert(point, from: superview)
		if local.y < headerHeight && pointer.isFree(at: local) { return self }
		return super.hitTest(point)
	}
	override func mouseDown(with event: NSEvent) {
		if pointer.isFree(at: convert(event.locationInWindow, from: nil)) {
			window?.performDrag(with: event)
		} else {
			super.mouseDown(with: event)
		}
	}
	private var generation = 0
	private var ready = false
	private var task: Task<Void, Never>?
	private var timeout: Task<Void, Never>?
	private let receiver = Receiver()
	private let retry = NSButton(title: "重新连接", target: nil, action: nil)
	private let progress = NSProgressIndicator()
	private let status = NSTextField(labelWithString: "")
	private final class Receiver: NSObject, WKScriptMessageHandler {
		weak var host: PluginPage?
		func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
			guard let host, host.signedIn, let origin = host.origin, message.frameInfo.isMainFrame,
				Origin(message.frameInfo.securityOrigin) == Origin(origin),
				case .message(let event) = PageMessage.read(message.body)
			else { return }
			host.receive(event)
		}
	}
	init(_ report: @escaping @convention(c) (Int32) -> Void, height: CGFloat, width: CGFloat) {
		headerHeight = height
		controlsWidth = width
		self.report = report
		let home = FileManager.default.homeDirectoryForCurrentUser
		channel = CommandChannel(dataDirectory: Pi.dataDirectory(of: Pi.defaultName, home: home))
		let config = WKWebViewConfiguration()
		config.userContentController.add(receiver, name: HostBridge.handler)
		LocalFiles.install(
			on: config.userContentController, route: .socket(dataDirectory: channel.dataDirectory), dialogs: dialogs)
		web = WKWebView(frame: .zero, configuration: config)
		super.init(frame: NSRect(x: 0, y: 0, width: 960, height: 700))
		receiver.host = self
		web.navigationDelegate = self
		web.uiDelegate = self
		web.allowsBackForwardNavigationGestures = true

		web.frame = bounds
		web.autoresizingMask = [.width, .height]
		addSubview(web)
		retry.target = self
		retry.action = #selector(start)
		progress.style = .spinning
		for view in [progress, retry, status] { addSubview(view) }
		setAccessibilityElement(true)
		setAccessibilityRole(.group)
		setAccessibilityLabel("AmazMe")
		start()
	}
	required init?(coder: NSCoder) { nil }
	override var acceptsFirstResponder: Bool { true }
	override func becomeFirstResponder() -> Bool {
		if ready {
			DispatchQueue.main.async { [weak self] in
				guard let self, self.window?.firstResponder === self else { return }
				self.window?.makeFirstResponder(self.web)
			}
		}
		return true
	}
	override func viewDidMoveToWindow() {
		super.viewDidMoveToWindow()
		dialogs.window = window
		guard let window else { return }
		DispatchQueue.main.async { [weak self, weak window] in
			guard let self, let window, self.window === window else { return }
			let rest = (window.accessibilityChildren() ?? []).filter { ($0 as? NSView) !== self }
			window.setAccessibilityChildren(rest + [self])
		}
	}
	override func layout() {
		super.layout()

		progress.frame = NSRect(x: bounds.midX - 12, y: bounds.midY - 12, width: 24, height: 24)
		status.sizeToFit()
		status.setFrameOrigin(NSPoint(x: bounds.midX - status.frame.width / 2, y: bounds.midY + 8))
		retry.frame = NSRect(x: bounds.midX - 60, y: bounds.midY - 40, width: 120, height: 32)
	}
	func update() {
		var flags: Int32 = 0
		if ready, let origin {
			flags = 4
			if let url = web.backForwardList.backItem?.url, PageRoute.isPage(url, of: origin) { flags |= 1 }
			if let url = web.backForwardList.forwardItem?.url, PageRoute.isPage(url, of: origin) { flags |= 2 }
		}
		if web.window?.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua { flags |= 8 }
		report(flags)
	}
	override func viewDidChangeEffectiveAppearance() {
		super.viewDidChangeEffectiveAppearance()
		update()
	}
	@objc func start() {
		task?.cancel()
		timeout?.cancel()
		generation += 1
		timeout = Task { [weak self] in
			do { try await Task.sleep(for: .seconds(45)) } catch { return }
			if let self, !self.ready { self.failed() }
		}
		signedIn = false
		ready = false
		origin = nil
		update()
		web.isHidden = true
		status.isHidden = true
		retry.isHidden = true
		progress.isHidden = false
		progress.startAnimation(nil)
		task = Task { [weak self, channel] in
			do {
				let address = try await channel.origin()
				guard let self, !Task.isCancelled else { return }
				guard address.port != 8799 else {
					self.failed()
					return
				}
				self.origin = address
				self.web.load(
					URLRequest(url: PageRoute.signInDocument(on: address), cachePolicy: .reloadIgnoringLocalCacheData))
			} catch { if !Task.isCancelled { self?.failed() } }
		}
	}
	private func failed() {
		timeout?.cancel()
		task?.cancel()
		generation += 1
		signedIn = false
		ready = false
		web.isHidden = true
		progress.stopAnimation(nil)
		progress.isHidden = true
		status.stringValue = "无法连接 AmazMe"
		status.isHidden = false
		retry.isHidden = false
		needsLayout = true
		update()
	}
	private func revealPage() {
		timeout?.cancel()
		ready = true
		web.isHidden = false
		progress.stopAnimation(nil)
		progress.isHidden = true
		status.isHidden = true
		retry.isHidden = true
		window?.makeFirstResponder(web)
		update()
	}
	private func send(_ message: HostMessage) {
		guard let origin, signedIn, let source = Origin(origin) else { return }
		web.callAsyncJavaScript(
			"""
			if(location.origin!==origin)return;
			const data=JSON.parse(json);
			if(data.kind==="hello") data.capabilities=["pointer","signIn","route"];
			window.dispatchEvent(new CustomEvent("pi-host",{detail:data}));
			""", arguments: ["json": message.json, "origin": source.serialized], in: nil, in: .page,
			completionHandler: nil)
	}
	private func receive(_ message: PageMessage) {
		switch message {
		case .hello(let appearance):
			setAppearance(appearance)
			sequence += 1
			send(.hello(sequence: sequence, values: areas))
		case .appearance(let appearance): setAppearance(appearance)
		case .ready(let id) where id == sequence: revealPage()
		case .pointer(let id, let ask, let control) where id == sequence:
			pointer.take(.init(ask: ask, control: control))
		case .route: update()
		case .signedOut(let id) where id == sequence: failed()
		default: break
		}
	}
	private func setAppearance(_ appearance: Appearance) {
		switch appearance {
		case .dark: window?.appearance = NSAppearance(named: .darkAqua)
		case .light: window?.appearance = NSAppearance(named: .aqua)
		case .system: window?.appearance = nil
		}
		update()
	}
	func navigate(_ action: Int32) {
		guard ready, let origin else {
			if action == 4 { start() }
			return
		}
		switch action {
		case 1, 2:
			let item = action == 1 ? web.backForwardList.backItem : web.backForwardList.forwardItem
			if let item, PageRoute.isPage(item.url, of: origin) { web.go(to: item) }
		case 3: send(.navigate(key: "/"))
		case 4: web.reload()
		default: break
		}
		window?.makeFirstResponder(web)
	}
	func webView(
		_ webView: WKWebView, decidePolicyFor action: WKNavigationAction,
		decisionHandler: @escaping @MainActor @Sendable (WKNavigationActionPolicy) -> Void
	) {
		guard let url = action.request.url, let origin else {
			decisionHandler(.cancel)
			return
		}
		if !signedIn {
			decisionHandler(
				action.targetFrame?.isMainFrame == true && PageRoute.isSignInDocument(url, of: origin)
					? .allow : .cancel)
			return
		}
		if action.shouldPerformDownload {
			decisionHandler(Origin(action.sourceFrame.securityOrigin) == Origin(origin) ? .download : .cancel)
			return
		}
		if action.targetFrame?.isMainFrame == false {
			decisionHandler(.allow)
			return
		}
		if action.targetFrame != nil, PageRoute.sameOrigin(url, origin), !PageRoute.isSignInDocument(url, of: origin) {
			decisionHandler(.allow)
			return
		}
		decisionHandler(.cancel)
		if action.navigationType == .linkActivated, ["http", "https", "mailto"].contains(url.scheme ?? "") {
			NSWorkspace.shared.open(url)
		}
	}
	func webView(
		_ webView: WKWebView, decidePolicyFor response: WKNavigationResponse,
		decisionHandler: @escaping @MainActor @Sendable (WKNavigationResponsePolicy) -> Void
	) {
		let attachment =
			(response.response as? HTTPURLResponse)?.value(forHTTPHeaderField: "Content-Disposition")?.lowercased()
			.hasPrefix("attachment") == true
		if let url = response.response.url, signedIn, PageRoute.sameOrigin(url, origin),
			attachment || !response.canShowMIMEType
		{
			decisionHandler(.download)
		} else {
			decisionHandler(.allow)
		}
	}
	func webView(_ webView: WKWebView, navigationAction: WKNavigationAction, didBecome download: WKDownload) {
		downloads.take(download)
	}
	func webView(_ webView: WKWebView, navigationResponse: WKNavigationResponse, didBecome download: WKDownload) {
		downloads.take(download)
	}
	func webView(_ webView: WKWebView, didCommit navigation: WKNavigation!) { dialogs.cancelOpen() }
	func webView(_ webView: WKWebView, didFinish navigation: WKNavigation!) {
		guard let origin, let url = webView.url else { return }
		if signedIn {
			web.isHidden = false
			update()
			return
		}
		guard PageRoute.isSignInDocument(url, of: origin) else { return }
		let ticket = generation
		task = Task { [weak self, channel] in
			do {
				switch await PageSignIn.checkKept(on: origin, in: webView) {
				case .valid: break
				case .none, .refused:
					try Task.checkCancellation()
					let link = try await channel.ownerLink(for: origin)
					guard case .kept = await PageSignIn.redeem(link, on: origin, in: webView) else {
						throw CommandChannelError.noPi
					}
				case .failed: throw CommandChannelError.noPi
				}
				guard let self, ticket == self.generation, !Task.isCancelled else { return }
				self.signedIn = true
				webView.load(URLRequest(url: origin))
				webView.isHidden = false
			} catch { if self?.generation == ticket && !Task.isCancelled { self?.failed() } }
		}
	}
	func webViewWebContentProcessDidTerminate(_ webView: WKWebView) { failed() }
	func webView(_ webView: WKWebView, didFailProvisionalNavigation navigation: WKNavigation!, withError error: Error) {
		if (error as NSError).code != NSURLErrorCancelled { failed() }
	}
	func webView(_ webView: WKWebView, didFail navigation: WKNavigation!, withError error: Error) {
		if (error as NSError).code != NSURLErrorCancelled { failed() }
	}
	func webView(
		_ webView: WKWebView, runOpenPanelWith parameters: WKOpenPanelParameters, initiatedByFrame frame: WKFrameInfo,
		completionHandler: @escaping @MainActor @Sendable ([URL]?) -> Void
	) {
		guard let window, signedIn, let origin, Origin(frame.securityOrigin) == Origin(origin) else {
			completionHandler(nil)
			return
		}
		let panel = NSOpenPanel()
		panel.allowsMultipleSelection = parameters.allowsMultipleSelection
		panel.canChooseDirectories = parameters.allowsDirectories
		Task {
			let response = await dialogs.opened(panel, on: window) { await panel.beginSheetModal(for: window) }
			completionHandler(response == .OK ? panel.urls : nil)
		}
	}
}

extension WKWebView: PageSignIn.Evaluator {
	func evaluate(_ script: String, arguments: sending [String: Any]) async throws -> Any? {
		let data = try await evaluatedJSON(script, arguments: arguments)
		return try JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed])
	}
	@MainActor private func evaluatedJSON(_ script: String, arguments: sending [String: Any]) async throws -> Data {
		let value = try await callAsyncJavaScript(script, arguments: arguments, in: nil, contentWorld: .page)
		return try JSONSerialization.data(withJSONObject: value ?? NSNull(), options: [.fragmentsAllowed])
	}
}
/// Returns the retained native plugin view and reports history and appearance changes.
@MainActor @_cdecl("am_page")
public func makePage(_ report: @escaping @convention(c) (Int32) -> Void, _ height: Double, _ width: Double)
	-> UnsafeMutableRawPointer
{
	Unmanaged.passRetained(PluginPage(report, height: height, width: width)).toOpaque()
}
/// Releases the constructor reference on zero or runs a window navigation command.
@MainActor @_cdecl("am_navigate")
public func navigatePage(_ raw: UnsafeMutableRawPointer, _ action: Int32) {
	let page = Unmanaged<PluginPage>.fromOpaque(raw)
	if action == 0 { page.release() } else { page.takeUnretainedValue().navigate(action) }
}
