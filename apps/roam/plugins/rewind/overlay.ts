// Keyboard shortcuts for the active main conversation.
import { getRewindState, openRewindDialog } from "./store.ts";

export function mountShortcuts() {
	const controller = new AbortController();
	const signal = controller.signal;
	// Keyboard shortcuts:
	// 1) Double-Esc when composer is empty (and no dialog/popup open): open Timeline & Branches.
	// 2) ArrowUp when composer is focused and empty: quick Edit latest user turn.
	let lastEsc = 0;
	document.addEventListener(
		"keydown",
		(e) => {
			if (e.key !== "Escape" && e.key !== "ArrowUp") {
				lastEsc = 0;
				return;
			}
			if (e.isComposing || e.keyCode === 229 || e.repeat || e.defaultPrevented || e.metaKey || e.ctrlKey || e.altKey)
				return;
			const st = getRewindState();
			if (!st.session || !st.canConfigure || st.dialog !== null || st.busyText !== null) return;
			if (document.querySelector('[role="dialog"], [data-providers-models], [data-providers-levels]')) {
				lastEsc = 0;
				return;
			}
			const id = CSS.escape(String(st.session));
			const views = document.querySelectorAll(`[data-transcript-session="${id}"],[data-coding-session="${id}"]`);
			const fields =
				views.length === 1
					? views[0]?.querySelectorAll<HTMLElement>('[data-composer-field] [data-message][contenteditable="true"]')
					: undefined;
			const composer = fields?.length === 1 ? fields[0] : null;
			if (!composer || !composer.getClientRects().length || composer.hasAttribute("data-popup-open")) return;
			const composerEmpty = !composer.textContent && !composer.querySelector(":not(br)");
			if (e.key === "Escape") {
				if (!composerEmpty || st.snapshot?.busy) {
					lastEsc = 0;
					return;
				}
				const now = performance.now();
				if (lastEsc && now - lastEsc <= 450) {
					lastEsc = 0;
					e.preventDefault();
					openRewindDialog({ kind: "timeline", tab: "turns" });
				} else {
					lastEsc = now;
				}
				return;
			}

			lastEsc = 0;
			if (document.activeElement === composer && composerEmpty) {
				const latest = st.snapshot?.turns.at(-1);
				const transcript = views[0]?.querySelector(`[data-transcript="${CSS.escape(String(st.conversation))}"]`);
				if (
					latest &&
					st.snapshot?.conversation === st.conversation &&
					!st.snapshot?.busy &&
					transcript &&
					!transcript.hasAttribute("data-transcript-running")
				) {
					e.preventDefault();
					openRewindDialog({ kind: "edit", turn: latest });
				}
			}
		},
		{ capture: true, signal },
	);

	return () => controller.abort();
}
