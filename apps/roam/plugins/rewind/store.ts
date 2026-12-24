// Client-side external store coordinating pi.rewind snapshot state, dialogs, toasts, and actions.

import type { SessionId } from "@earendil-works/pi-roam/v1";
import type { ConversationKey } from "@earendil-works/pi-roam/v1/harness";
import type { MessageSource } from "@earendil-works/pi-roam/v1/web/transcript";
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
	readonly prefill: { readonly text: string } | null;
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
	prefill: null,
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

/** A fork can display another conversation's entry. Resolve actions only for the owning transcript. */
const indices = new WeakMap<RewindSnapshot, Record<"user" | "answer", Map<number, TurnInfo>>>();
export function turnForMessage(state: RewindStoreState, source: MessageSource | undefined, kind: "user" | "answer") {
	if (
		!source ||
		!state.canConfigure ||
		source.session !== state.session ||
		source.conversation !== state.conversation ||
		source.conversation !== state.snapshot?.conversation
	)
		return;
	let index = indices.get(state.snapshot);
	if (!index) {
		index = { user: new Map(), answer: new Map() };
		for (const turn of state.snapshot.turns) {
			index.user.set(turn.userEntryId, turn);
			if (turn.answerEntryId !== null) index.answer.set(turn.answerEntryId, turn);
		}
		indices.set(state.snapshot, index);
	}
	return index[kind].get(source.entry);
}

/** A turn without writes shares the next checkpoint, up to the first uncertain operation. */
export function checkpointFor(snapshot: RewindSnapshot | null, index: number) {
	if (!snapshot) return;
	for (let i = index; i < snapshot.turns.length; i++) {
		const turn = snapshot.turns[i]!;
		if (turn.checkpoint || turn.fileBarrier) return turn.checkpoint;
	}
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
	if (dialog?.kind === "timeline") void state.actions?.refresh();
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
