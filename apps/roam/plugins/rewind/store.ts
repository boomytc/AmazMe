// Client-side external store coordinating pi.rewind snapshot state, dialogs, toasts, and actions.

import type { SessionId } from "@earendil-works/pi-roam/v1";
import type { ConversationKey } from "@earendil-works/pi-roam/v1/harness";
import type { AnswerFootProps } from "@earendil-works/pi-roam/v1/web/transcript";
import { useSyncExternalStore } from "react";
import type { RestorePreview, RewindSnapshot, TurnInfo } from "./contract.ts";

export type RewindDialog =
	| { readonly kind: "timeline"; readonly tab: "turns" | "branches" }
	| { readonly kind: "edit"; readonly turn: TurnInfo }
	| { readonly kind: "rewind"; readonly turn: TurnInfo };

export type RewindToast = {
	readonly text: string;
	readonly isError?: boolean;
	readonly canUndoFiles?: boolean;
};

export type RewindActions = {
	refresh(): Promise<void>;
	switchBranch(conversation: ConversationKey): Promise<void>;
	editAndResend(turn: TurnInfo, text: string, preview?: RestorePreview): Promise<void>;
	forkFromAnswer(turn: TurnInfo): Promise<void>;
	rewindTo(turn: TurnInfo, fillComposer: boolean, preview?: RestorePreview): Promise<void>;
	previewRestore(checkpointId: string): Promise<RestorePreview>;
	undoFileRestore(): Promise<void>;
};

export type RewindStoreState = {
	readonly session: SessionId | null;
	readonly conversation: ConversationKey | null;
	readonly canSend: boolean;
	readonly canStop: boolean;
	readonly canConfigure: boolean;
	readonly snapshot: RewindSnapshot | null;
	readonly dialog: RewindDialog | null;
	readonly busyText: string | null;
	readonly toast: RewindToast | null;
	readonly actions: RewindActions | null;
};

const INITIAL: RewindStoreState = {
	session: null,
	conversation: null,
	canConfigure: false,
	canSend: false,
	canStop: false,
	snapshot: null,
	dialog: null,
	busyText: null,
	toast: null,
	actions: null,
};

let state: RewindStoreState = INITIAL;
const listeners = new Set<() => void>();
let toastTimer: ReturnType<typeof setTimeout> | undefined;

function emit() {
	for (const fn of listeners) fn();
}

export function getRewindState(): RewindStoreState {
	return state;
}

/** Only offer a fork in the main transcript that owns the snapshot. A side conversation can
 * display an identical answer and even the same entry after a fork. */
export function turnForAnswer(state: RewindStoreState, source: AnswerFootProps["source"]): TurnInfo | undefined {
	if (
		!source ||
		!state.canConfigure ||
		source.session !== state.session ||
		source.conversation !== state.conversation ||
		source.conversation !== state.snapshot?.conversation
	)
		return;
	return state.snapshot.turns.find((turn) => turn.answerEntryId === source.entry);
}

export function subscribeRewind(fn: () => void): () => void {
	listeners.add(fn);
	return () => listeners.delete(fn);
}

export function useRewindState(): RewindStoreState {
	return useSyncExternalStore(subscribeRewind, getRewindState, getRewindState);
}

export function patchRewindState(patch: Partial<RewindStoreState>) {
	const changed =
		(patch.actions !== undefined && patch.actions !== state.actions) ||
		(patch.conversation !== undefined && patch.conversation !== state.conversation);
	state = { ...(changed ? INITIAL : state), ...patch };
	emit();
}

export function openRewindDialog(dialog: RewindDialog | null) {
	if (dialog && (state.busyText || !state.actions)) return;
	if (dialog && dialog.kind !== "timeline") {
		const current = state.snapshot?.turns[dialog.turn.index];
		if (!current || current.userEntryId !== dialog.turn.userEntryId || current.text !== dialog.turn.text) return;
		dialog = { ...dialog, turn: current };
	}
	patchRewindState({ dialog });
}

export function showRewindToast(toast: RewindToast | null, durationMs = 5000) {
	if (toastTimer) clearTimeout(toastTimer);
	patchRewindState({ toast });
	if (toast && durationMs > 0) {
		toastTimer = setTimeout(() => {
			if (state.toast === toast) patchRewindState({ toast: null });
		}, durationMs);
	}
}

export function prefillComposerText(text: string) {
	if (!text) return;
	const { actions, session, conversation } = state;
	if (!actions || !session || !conversation) return;
	let attempts = 0;
	const tryFill = () => {
		if (state.actions !== actions || state.dialog || state.busyText) return;
		const id = CSS.escape(String(session));
		const root = `[data-transcript-session="${id}"], [data-coding-session="${id}"]`;
		const views = document.querySelectorAll(root);
		const view = views.length === 1 ? views[0] : undefined;
		const fields = view?.querySelectorAll<HTMLElement>(
			'[data-composer-field] [data-message][contenteditable="true"]',
		);
		const field = fields?.length === 1 ? fields[0] : undefined;
		if (
			!field ||
			!field.getClientRects().length ||
			view?.querySelector("[data-transcript]")?.getAttribute("data-transcript") !== String(conversation)
		) {
			if (++attempts < 25) setTimeout(tryFill, 80);
			else
				showRewindToast({
					text: "无法确认目标输入框，原消息仍保留在历史版本中",
				});
			return;
		}
		// Never select or replace a draft, including whitespace, mentions or upload chips.
		const empty = () => !field.textContent && !field.querySelector(":not(br)");
		if (!empty()) {
			showRewindToast({ text: "已保留现有草稿，未填入原消息" });
			return;
		}
		field.focus();
		if (state.actions !== actions || document.activeElement !== field || !empty()) return;
		window.getSelection()?.collapse(field, 0);
		if (!document.execCommand("insertText", false, text))
			showRewindToast({
				text: "无法自动填入原消息，请从历史版本复制",
				isError: true,
			});
	};
	setTimeout(tryFill, 80);
}
