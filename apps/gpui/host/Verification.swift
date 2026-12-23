import AppKit
import WebKit

// Only reachable in the offline, nonpersistent test host, with no local bridge.
extension Workspace {
	func verify() {
		NSApp.activate()
		window?.makeKeyAndOrderFront(nil)
		DispatchQueue.main.asyncAfter(deadline: .now() + 20) { exit(11) }
		loadHTMLString(
			"""
			<!doctype html><html lang="zh-Hans"><meta charset="utf-8">
			<textarea aria-label="消息">🙂旧字</textarea>
			<div role="textbox" contenteditable="true" aria-label="草稿">测试中文选区</div>
			<script>
			const editor=document.querySelector("textarea");
			const rich=document.querySelector('div');
			rich.addEventListener('focus',()=>getSelection().collapse(rich.firstChild,0));
			const events=[];
			for (const name of ["compositionstart","compositionend","keydown"])
			    editor.addEventListener(name, e=>events.push(e.type));
			</script></html>
			""", baseURL: nil)
	}

	func checkInput() async throws {
		guard let window, window.makeFirstResponder(self), let input = window.firstResponder as? NSTextInputClient
		else { exit(12) }
		_ = try await evaluateJavaScript("editor.focus();editor.setSelectionRange(2,4)")
		let selection = NSRange(location: NSNotFound, length: 0)
		input.setMarkedText("zhong", selectedRange: NSRange(location: 5, length: 0), replacementRange: selection)
		guard
			try await evaluateJavaScript("events.includes('compositionstart') && editor.value==='🙂zhong'") as? Bool
				== true
		else { exit(13) }
		signal(12)
	}
	func commitMarked() async throws {
		guard let input = window?.firstResponder as? NSTextInputClient, document.composing else { exit(23) }
		input.insertText("中文", replacementRange: NSRange(location: NSNotFound, length: 0))
		guard
			try await evaluateJavaScript("editor.value==='🙂中文' && events.join()==='compositionstart,compositionend'")
				as? Bool == true
		else { exit(14) }
		_ = try await evaluateJavaScript("editor.setSelectionRange(2,4,'backward')")
		signal(10)
	}
	func checkReturn() async throws {
		guard let window, window.firstResponder is NSTextInputClient,
			try await evaluateJavaScript(
				"""
				   document.activeElement===editor && editor.selectionStart===2 && editor.selectionEnd===4 &&
				   editor.selectionDirection==='backward' && editor.value==='🙂中文' && !events.includes('keydown')
				""") as? Bool == true
		else { exit(15) }
		guard let children = window.accessibilityChildren(), children.contains(where: { ($0 as? NSView) === self }),
			let root = window.contentView, let tools = root.accessibilityChildren(), !tools.isEmpty
		else { exit(16) }
		_ = try await evaluateJavaScript(
			"rich.focus();getSelection().setBaseAndExtent(rich.firstChild,6,rich.firstChild,4)")
		signal(11)
	}
	// AccessKit exposes Objective-C accessibility selectors on its nodes.
	func checkToolbar(focus: Int) {
		guard let root = window?.contentView?.accessibilityChildren()?.first as? NSObject,
			let bar = (root.value(forKey: "accessibilityChildren") as? [NSObject])?.first,
			bar.value(forKey: "accessibilityRole") as? String == "AXToolbar",
			let buttons = bar.value(forKey: "accessibilityChildren") as? [NSObject],
			buttons.compactMap({ $0.value(forKey: "accessibilityTitle") as? String }) == [
				"返回", "重新连接", "放大", "缩小", "实际大小",
			],
			buttons.allSatisfy({ $0.value(forKey: "accessibilityRole") as? String == "AXButton" })
		else { exit(24) }
		guard window?.isKeyWindow == true else { exit(25) }
		for (index, button) in buttons.enumerated() {
			guard button.value(forKey: "isAccessibilityFocused") as? Bool == (index == focus) else { exit(26) }
			guard let bounds = (button.value(forKey: "accessibilityFrame") as? NSValue)?.rectValue,
				let frame = window?.frame, frame.contains(bounds), bounds.height >= 32, bounds.width >= 32
			else { exit(27) }
		}
	}

	func checkRich() async throws {
		guard
			try await evaluateJavaScript(
				"""
				    document.activeElement===rich && getSelection().anchorOffset===6 &&
				    getSelection().focusOffset===4 && getSelection().toString()==='选区'
				""") as? Bool == true
		else { exit(19) }
		print(
			"PASS rich-text selection, WebKit marked text, UTF-16 selection, GPUI focus round trip, AX button names, roles, order, bounds and focus"
		)
		exit(0)
	}
}
