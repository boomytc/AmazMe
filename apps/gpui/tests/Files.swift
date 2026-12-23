// Only files in our fresh sandbox are used. Restore the item via the exact result from trashItem.
import AppKit

@main struct Files {
	@MainActor static func main() throws {
		precondition(
			RequestForm.durationIndex(nil) == 1 && RequestForm.durationIndex(0) == 5
				&& RequestForm.durationIndex(900000) == 0)
		let painted = TerminalStyle(runs: [[4, 3, 0x112233, 0x445566, 9]], offset: 0, mouse: true, arrows: false).paint(
			"🙂中文ABC", .monospacedSystemFont(ofSize: 13, weight: .regular), .black)
		precondition(
			painted.attribute(.foregroundColor, at: 4, effectiveRange: nil) as? NSColor == panelColor(0x112233))
		precondition(
			painted.attribute(.backgroundColor, at: 4, effectiveRange: nil) as? NSColor == panelColor(0x445566))
		precondition(painted.attribute(.underlineStyle, at: 4, effectiveRange: nil) != nil)
		let fm = FileManager.default
		let root = fm.temporaryDirectory.resolvingSymlinksInPath().appendingPathComponent(
			"desktop-files-" + UUID().uuidString)
		try fm.createDirectory(at: root, withIntermediateDirectories: false)
		defer { try? fm.removeItem(at: root) }
		let url = root.appendingPathComponent("笔记.txt")
		let old = Data("初稿".utf8)
		let new = Data("新内容".utf8)
		try LocalAction.write(old, to: url, previous: nil)
		try LocalAction.write(new, to: url, previous: old)
		func refused(_ test: () throws -> Void) {
			do {
				try test()
				fatalError("operation not rejected")
			} catch {}
		}
		refused { try LocalAction.write(old, to: url, previous: old) }
		refused { try LocalAction.write(old, to: url, previous: nil) }
		refused { try LocalAction.rename(url, to: "../invalid") }
		let alias = root.appendingPathComponent("link")
		try fm.createSymbolicLink(at: alias, withDestinationURL: url)
		refused { _ = try LocalAction.checked(alias) }
		try LocalAction.rename(url, to: "新笔记.txt")
		let renamed = root.appendingPathComponent("新笔记.txt")
		guard let moved = try LocalAction.trash(renamed), !fm.fileExists(atPath: renamed.path) else {
			fatalError("trash")
		}
		try fm.moveItem(at: moved, to: renamed)
		let restored = try Data(contentsOf: renamed)
		precondition(restored == new)
		print("PASS file creation, edit conflict, symlink refusal, rename, Trash and recovery")
	}
}
