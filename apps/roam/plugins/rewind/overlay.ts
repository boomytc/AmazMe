// Transcript DOM overlay attaching per-turn Edit, Rewind, and Fork controls onto own user bubbles.

import type { TurnInfo } from "./contract.ts";
import { getRewindState, openRewindDialog, subscribeRewind } from "./store.ts";

export function mountOverlay(label: string, hint: string): () => void {
	const controller = new AbortController();
	const signal = controller.signal;
	const attached = new WeakMap<Element, HTMLElement>();

	function clearBar(el: Element) {
		const bar = attached.get(el);
		if (bar) {
			bar.remove();
			attached.delete(el);
		}
	}

	function renderControls(bubble: Element, turn: TurnInfo, canConfigure: boolean, busy: boolean) {
		let container = attached.get(bubble);
		if (!container || !bubble.contains(container)) {
			container = document.createElement("div");
			container.className = "pi-rewind-user-controls";
			(bubble.querySelector("[data-transcript-actions]") ?? bubble).append(container);
			attached.set(bubble, container);
		}

		const sig = `${turn.userEntryId}:${canConfigure}:${busy}`;
		if (container.getAttribute("data-rewind-sig") === sig) return;
		container.setAttribute("data-rewind-sig", sig);
		container.replaceChildren();

		if (canConfigure) {
			const hover = document.createElement("span");
			hover.className = "pi-rewind-hover-actions";

			const rewindBtn = document.createElement("button");
			rewindBtn.type = "button";
			rewindBtn.className = "pi-rewind-icon-btn";
			rewindBtn.textContent = label;
			rewindBtn.title = hint;
			rewindBtn.disabled = busy;
			rewindBtn.addEventListener("click", (e) => {
				e.stopPropagation();
				openRewindDialog({ kind: "rewind", turn });
			});

			hover.append(rewindBtn);
			container.append(hover);
		}
	}

	function sync() {
		const { snapshot, session, conversation, canConfigure, busyText } = getRewindState();
		const turns = new Map(snapshot?.turns.map((t) => [`e:${t.userEntryId}`, t] as const));
		for (const bubble of document.querySelectorAll('[data-transcript-user="own"]')) {
			const row = bubble.closest("[data-row-key]");
			const key = row?.getAttribute("data-row-key");
			const scope = row?.closest("[data-transcript-session],[data-coding-session]");
			const turn = key ? turns.get(key as `e:${number}`) : undefined;
			if (
				!turn ||
				!session ||
				snapshot?.conversation !== conversation ||
				(scope?.getAttribute("data-transcript-session") ?? scope?.getAttribute("data-coding-session")) !==
					String(session) ||
				row?.closest("[data-transcript]")?.getAttribute("data-transcript") !== String(conversation) ||
				bubble.matches("[data-pending],[data-transcript-progress]") ||
				bubble.querySelector("[data-transcript-action],[data-transcript-note]")
			) {
				clearBar(bubble);
				continue;
			}
			renderControls(bubble, turn, canConfigure, busyText !== null);
		}
	}

	// Keyboard shortcuts:
	// 1) Double-Esc when composer is empty (and no dialog/popup open): open Timeline & Branches.
	// 2) ArrowUp when composer is focused and empty: quick Edit latest user turn.
	let lastEsc = 0;
	document.addEventListener(
		"keydown",
		(e) => {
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
				if (now - lastEsc <= 450) {
					lastEsc = 0;
					e.preventDefault();
					void st.actions?.refresh();
					openRewindDialog({ kind: "timeline", tab: "turns" });
				} else {
					lastEsc = now;
				}
				return;
			}

			lastEsc = 0;
			if (
				e.key === "ArrowUp" &&
				composer &&
				document.activeElement === composer &&
				composerEmpty &&
				!composer.hasAttribute("data-popup-open")
			) {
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

	let scheduled = false;
	const scheduleSync = () => {
		if (scheduled) return;
		scheduled = true;
		requestAnimationFrame(() => {
			scheduled = false;
			if (!signal.aborted) sync();
		});
	};

	const observer = new MutationObserver(scheduleSync);
	observer.observe(document.body, { childList: true, subtree: true, attributeFilter: ["data-transcript-progress"] });
	const unsub = subscribeRewind(scheduleSync);
	sync();

	return () => {
		controller.abort();
		observer.disconnect();
		unsub();
		for (const el of document.querySelectorAll(".pi-rewind-user-controls")) {
			el.remove();
		}
	};
}
