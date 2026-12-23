import AppKit
import Testing
import WebKit

@testable import PiKit

@Suite(.app, .timeLimit(.minutes(1))) struct LocalFilesTests {
	@Test func malformedRequestsAreRefused() throws {
		for request in [
			["action": "unknown"], ["action": "save"], ["action": "reveal", "path": "~/secret"],
			["action": "preview", "path": "https://example.com"], ["action": "file", "path": "/bad\0name"],
			["action": "save", "path": "/a", "destination": "/b"],
		] {
			#expect(LocalFiles.Request(request) == nil)
		}
		let request = try #require(LocalFiles.Request(["action": "folder", "path": "/tmp/项目 %20"]))
		#expect(request.url?.path(percentEncoded: false) == "/tmp/项目 %20")
		#expect(LocalFiles.Request(["action": "file"]) != nil)
	}

	@Test func saveAsCopiesOnlyRegularFilesAndPreservesTheOriginal() async throws {
		let fm = FileManager.default
		let folder = fm.temporaryDirectory.appending(path: UUID().uuidString)
		try fm.createDirectory(at: folder, withIntermediateDirectories: false)
		defer { try? fm.removeItem(at: folder) }
		let source = folder.appending(path: "项目.txt")
		let output = folder.appending(path: "copy %.txt")
		let link = folder.appending(path: "link")
		try Data("one".utf8).write(to: source)
		try await LocalFiles.save(source, to: output)
		#expect(try Data(contentsOf: output) == Data("one".utf8))
		try Data("two".utf8).write(to: source)
		try await LocalFiles.save(source, to: output)
		try await LocalFiles.save(source, to: source)
		try fm.createSymbolicLink(at: link, withDestinationURL: source)
		await #expect(throws: (any Error).self) { try await LocalFiles.save(folder, to: output) }
		await #expect(throws: (any Error).self) { try await LocalFiles.save(link, to: output) }
		await #expect(throws: (any Error).self) { try await LocalFiles.save(output, to: link) }
		#expect(try Data(contentsOf: source) == Data("two".utf8))
		#expect(try Data(contentsOf: output) == Data("two".utf8))
	}

	@Test @MainActor func onlySocketPagesHaveTheHandler() async throws {
		let url = URL(string: "http://127.0.0.1:8899")!
		for local in [false, true] {
			let route: Pi.Route =
				local
				? .socket(dataDirectory: FileManager.default.temporaryDirectory)
				: .radius(
					gateway: "example.com", organization: "test", server: "test",
					via: FileManager.default.temporaryDirectory)
			var configuration = WebPage.Configuration()
			configuration.websiteDataStore = .nonPersistent()
			let dialogs = PageDialogs()
			LocalFiles.install(on: configuration.userContentController, route: route, dialogs: dialogs)
			let page = WebPage(configuration: configuration, dialogPresenter: dialogs)
			for try await _ in page.load(
				simulatedRequest: URLRequest(url: url), responseHTML: "<title>File panel</title>")
			{}
			let has = try await page.callJavaScript("return !!window.webkit?.messageHandlers?.amazmeFiles") as? Bool
			#expect(has == local)
			if local {
				let closed =
					try await page.callJavaScript(
						"return (await window.webkit.messageHandlers.amazmeFiles.postMessage({action:'folder'})) === null"
					) as? Bool
				#expect(closed == true)
			}
		}
	}
}

extension OnScreen {
	@Suite @MainActor struct NativePickerTests {
		@Test func aSingleFileOrFolder() {
			for folder in [true, false] {
				let picker = LocalFiles.picker(folder: folder, start: nil)
				#expect(picker.canChooseDirectories == folder)
				#expect(picker.canChooseFiles != folder)
				#expect(!picker.allowsMultipleSelection)
				#expect(picker.canCreateDirectories == folder)
			}
		}
	}
}
