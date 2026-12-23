import WebKit

/// Keeps selections within each document and reports its input state and color preference.
@MainActor
final class Document: NSObject, WKScriptMessageHandler {
	var composing = false
	static let world = WKContentWorld.world(name: "AmazMeView")
	private let signal: @convention(c) (Int32) -> Void
	init(_ signal: @escaping @convention(c) (Int32) -> Void) { self.signal = signal }
	func install(on controller: WKUserContentController) {
		controller.add(self, contentWorld: Self.world, name: "appearance")
		controller.addUserScript(
			WKUserScript(source: Self.script, injectionTime: .atDocumentEnd, forMainFrameOnly: true, in: Self.world))
	}
	func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
		guard message.frameInfo.isMainFrame, let theme = message.body as? String else { return }
		if theme == "begin" || theme == "end" {
			composing = theme == "begin"
			return
		}
		signal(theme == "light" ? 1 : theme == "dark" ? 2 : 0)
	}

	private static let script = """
		(() => {
		    const html = document.documentElement;
		    const update = () => webkit.messageHandlers.appearance.postMessage(["light","dark"].includes(html.dataset.colorScheme) ? html.dataset.colorScheme : "");
		    new MutationObserver(update).observe(html, {attributes:true, attributeFilter:['data-color-scheme']});
		    update();

		    let saved, composing = false;
		    addEventListener('compositionstart', () => { composing = true; saved = null; webkit.messageHandlers.appearance.postMessage('begin'); }, true);
		    addEventListener('compositionend', () => { composing = false; webkit.messageHandlers.appearance.postMessage('end'); }, true);
		    for (const event of ['pointerdown','keydown','beforeinput','pagehide']) {
		        addEventListener(event, () => { saved = null; }, true);
		    }
		    window.remember = () => {
		        saved = null;
		        const editor = document.activeElement, s = getSelection();
		        if (composing || !editor?.isContentEditable || !s?.rangeCount ||
		            !editor.contains(s.anchorNode) || !editor.contains(s.focusNode)) return;
		        saved = {editor, a:s.anchorNode, i:s.anchorOffset, b:s.focusNode, j:s.focusOffset};
		    };
		    // The rich editor resets its caret in its focus handler. Restore the
		    // original direction after that handler, never over subsequent input.
		    window.restore = () => {
		        const snapshot = saved;
		        if (!snapshot) return;
		        const afterFocus = () => requestAnimationFrame(() => {
		            if (saved === snapshot) apply();
		        });
		        if (!document.hasFocus()) addEventListener('focus', afterFocus, {once:true});
		        afterFocus();
		    };
		    function apply() {
		        if (!saved) return;
		        const {editor,a,i,b,j} = saved;
		        if (document.hasFocus()) saved = null;
		        if (composing || !editor.isConnected || !editor.contains(a) || !editor.contains(b) ||
		            document.activeElement !== editor || i > (a.length ?? a.childNodes.length) ||
		            j > (b.length ?? b.childNodes.length)) return;
		        getSelection().setBaseAndExtent(a,i,b,j);
		    };
		})();
		"""
}
