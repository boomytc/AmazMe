import AppKit
import SwiftUI
import WebKit

@main struct Control {
	@MainActor static func main() throws {
		let app = NSApplication.shared
		app.setActivationPolicy(.regular)
		let workload = Workload("SwiftUI", CommandLine.arguments[1])
		var configuration = WebPage.Configuration()
		configuration.websiteDataStore = .nonPersistent()
		configuration.userContentController.add(workload, name: "benchmark")
		let page = WebPage(configuration: configuration)
		let width: CGFloat = CommandLine.arguments.contains("--narrow") ? 460 : 1100
		let window = NSWindow(
			contentRect: NSRect(x: 0, y: 0, width: width, height: 672), styleMask: [.titled, .closable],
			backing: .buffered, defer: false)
		window.title = "AmazMe 对照"
		window.contentView = NSHostingView(rootView: WebView(page).frame(width: width, height: 672))
		window.center()
		window.makeKeyAndOrderFront(nil)
		app.activate()
		workload.hostReady()
		let html = try workload.html(in: URL(filePath: CommandLine.arguments[2]))
		Task { @MainActor in
			do { for try await _ in page.load(html: html) {} } catch {
				print(error)
				exit(7)
			}
		}
		app.run()
	}
}
