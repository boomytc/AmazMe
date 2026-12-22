import type { Attachment, EffectHold, Preview, Receipt, Snapshot, Stream } from "../generated/contracts.ts";
import type { Locale } from "../locale.ts";
import { type MessageKey, translate } from "../strings.ts";
import { isRecord, parseContract } from "./api.ts";

export const settled = new Set<Receipt["status"]>(["succeeded", "cancelled", "interrupted", "failed", "unknown"]);

const REQUEST_STATUS_KEYS: Readonly<Record<Receipt["status"], MessageKey>> = {
	queued: "request.status.queued",
	running: "request.status.running",
	waiting_approval: "request.status.waitingApproval",
	waiting_input: "request.status.waitingInput",
	waiting_children: "request.status.waitingChildren",
	waiting_time: "request.status.waitingTime",
	waiting_host: "request.status.waitingHost",
	cancelling: "request.status.cleaning",
	cleaning: "request.status.cleaning",
	blocked: "request.status.blocked",
	succeeded: "request.status.succeeded",
	cancelled: "request.status.cancelled",
	interrupted: "request.status.interrupted",
	failed: "request.status.failed",
	unknown: "request.status.unknown",
};

export function requestStatusCopy(locale: Locale, status: Receipt["status"]): string {
	return translate(locale, REQUEST_STATUS_KEYS[status]);
}

const utf8Encoder = new TextEncoder();
const receiptByteSizeCache = new WeakMap<Receipt, number>();

function receiptByteSize(row: Receipt): number {
	const cached = receiptByteSizeCache.get(row);
	if (cached !== undefined) return cached;
	const size = utf8Encoder.encode(JSON.stringify(row)).length;
	receiptByteSizeCache.set(row, size);
	return size;
}

export function seq(value: string | undefined): bigint {
	if (!value || !/^(0|[1-9][0-9]{0,17})$/.test(value)) throw new Error("stream_invalid_seq");
	return BigInt(value);
}

function upsert<T, K extends keyof T>(items: T[], item: T, key: K): void {
	const index = items.findIndex((old) => old[key] === item[key]);
	if (index < 0) items.push(item);
	else items[index] = item;
}

function filterIfNeeded<T>(items: T[], predicate: (item: T) => boolean): T[] {
	for (let index = 0; index < items.length; index++) {
		if (!predicate(items[index]!)) {
			const kept = items.slice(0, index);
			for (let next = index + 1; next < items.length; next++) {
				const candidate = items[next]!;
				if (predicate(candidate)) kept.push(candidate);
			}
			return kept;
		}
	}
	return items;
}

function previewMatches(preview: Preview, receipt: Receipt | undefined): boolean {
	return receipt !== undefined && !receipt.decision && !settled.has(receipt.status) && preview.run_id === receipt.run_id && preview.generation === receipt.generation;
}

interface TrimChangeFlags {
	readonly requestsChanged: boolean;
	readonly effectsChanged: boolean;
	readonly approvalsChanged: boolean;
	readonly questionsChanged: boolean;
	readonly previewsChanged: boolean;
	readonly eventsChanged: boolean;
}

/** Bound incremental presentation history with structural sharing so unchanged turns keep identity. */
function trim(model: Snapshot, flags: TrimChangeFlags): Snapshot {
	let requests = model.requests;
	let approvals = model.approvals ?? [];
	let questions = model.questions ?? [];
	let previews = model.previews ?? [];
	let events = model.events;

	if (flags.requestsChanged || flags.effectsChanged) {
		const held = new Set((model.effects ?? []).filter((effect) => !effect.reconciled || !effect.resource_clean).map((effect) => effect.request_id));
		const done = requests
			.filter((row) => settled.has(row.status))
			.sort((a, b) => (seq(a.revision) < seq(b.revision) ? -1 : seq(a.revision) > seq(b.revision) ? 1 : 0));
		const keep = new Set(done.filter((row) => row.kind === "root" && row.text).slice(-20).map((row) => row.request_id));
		for (const row of done.filter((row) => row.kind === "root" && !row.text).slice(-20)) keep.add(row.request_id);
		let bytes = 0;
		for (const row of done.filter((row) => row.kind !== "root").slice(-20).reverse()) {
			if (held.has(row.request_id)) continue;
			const size = receiptByteSize(row);
			if (bytes + size > 512 * 1024) continue;
			bytes += size;
			keep.add(row.request_id);
		}
		requests = filterIfNeeded(requests, (row) => !settled.has(row.status) || keep.has(row.request_id) || held.has(row.request_id));
	}

	const requestById = flags.requestsChanged || flags.effectsChanged || flags.approvalsChanged || flags.questionsChanged || flags.previewsChanged
		? new Map(requests.map((row) => [row.request_id, row]))
		: undefined;

	if (requestById !== undefined && (flags.requestsChanged || flags.effectsChanged || flags.approvalsChanged)) {
		approvals = filterIfNeeded(approvals, (item) => requestById.has(item.request_id) || item.state === "pending");
	}
	if (requestById !== undefined && (flags.requestsChanged || flags.effectsChanged || flags.questionsChanged)) {
		questions = filterIfNeeded(questions, (question) => {
			if (question.state !== "pending") return false;
			const request = requestById.get(question.request_id);
			return request !== undefined && request.status === "waiting_input" && !request.cancel_requested && !request.decision;
		});
	}
	if (requestById !== undefined && (flags.requestsChanged || flags.effectsChanged || flags.previewsChanged)) {
		previews = filterIfNeeded(previews, (item) => previewMatches(item, requestById.get(item.request_id)));
	}
	if (flags.eventsChanged && events.length > 200) {
		events = events.slice(-200);
	}
	if (
		requests === model.requests &&
		approvals === model.approvals &&
		questions === model.questions &&
		previews === model.previews &&
		events === model.events
	) {
		return model;
	}
	return { ...model, requests, approvals, questions, previews, events };
}

/** Reject an entire malformed transaction before either the rendered state or ACK advances. */
export function applyFrame(previous: Snapshot | undefined, frame: Stream, binding: Attachment): Snapshot {
	if (frame.binding_id !== binding.attachment_id || !frame.stream_id) throw new Error("stream_binding_mismatch");
	const batches = frame.batches ?? [];
	if (frame.snapshot) {
		const snapshot = frame.snapshot;
		if (batches.length || snapshot.session_id !== binding.session_id || snapshot.stream_id !== frame.stream_id) throw new Error("stream_snapshot_mismatch");
		seq(snapshot.seq);
		if (previous?.stream_id === snapshot.stream_id && seq(snapshot.seq) < seq(previous.seq)) throw new Error("stream_snapshot_regression");
		for (const preview of snapshot.previews ?? []) seq(preview.preview_seq);
		return {
			...snapshot,
			requests: [...snapshot.requests],
			events: [...snapshot.events],
			approvals: [...(snapshot.approvals ?? [])],
			previews: [...(snapshot.previews ?? [])],
			effects: [...(snapshot.effects ?? [])],
			questions: [...(snapshot.questions ?? [])],
		};
	}
	if (!previous || frame.resync || frame.stream_id !== previous.stream_id || !batches.length || batches.length > 16) throw new Error("stream_resync_required");

	let requests = previous.requests;
	let events = previous.events;
	let approvals = previous.approvals ?? [];
	let previews = previous.previews ?? [];
	let effects: EffectHold[] = previous.effects ?? [];
	let questions = previous.questions ?? [];
	let state = previous.state;
	let currentSeq = previous.seq;

	let requestsChanged = false;
	let eventsChanged = false;
	let approvalsChanged = false;
	let previewsChanged = false;
	let effectsChanged = false;
	let questionsChanged = false;

	const ownRequests = (): Receipt[] => {
		if (!requestsChanged) {
			requests = [...requests];
			requestsChanged = true;
		}
		return requests;
	};
	const ownEvents = () => {
		if (!eventsChanged) {
			events = [...events];
			eventsChanged = true;
		}
		return events;
	};
	const ownApprovals = () => {
		if (!approvalsChanged) {
			approvals = [...approvals];
			approvalsChanged = true;
		}
		return approvals;
	};
	const ownPreviews = () => {
		if (!previewsChanged) {
			previews = [...previews];
			previewsChanged = true;
		}
		return previews;
	};
	const ownEffects = (): EffectHold[] => {
		if (!effectsChanged) {
			effects = [...effects];
			effectsChanged = true;
		}
		return effects;
	};
	const ownQuestions = () => {
		if (!questionsChanged) {
			questions = [...questions];
			questionsChanged = true;
		}
		return questions;
	};

	let cursor = seq(currentSeq);
	let last: bigint | undefined;
	for (const batch of batches) {
		const number = seq(batch.seq);
		if (
			batch.stream_id !== previous.stream_id ||
			seq(batch.revision) !== number ||
			seq(batch.base_revision) !== number - 1n ||
			!batch.events.length ||
			batch.events.some((event) => event.seq !== batch.seq) ||
			(last !== undefined && number !== last + 1n)
		)
			throw new Error("stream_batch_invalid");
		last = number;
		if (number <= cursor) continue;
		if (number !== cursor + 1n || seq(batch.base_revision) !== seq(currentSeq)) throw new Error("stream_gap");
		for (const event of batch.events) {
			if (event.receipt) {
				if (event.receipt.request_id !== event.request_id || event.receipt.revision !== batch.revision) throw new Error("stream_receipt_mismatch");
				upsert(ownRequests(), event.receipt, "request_id");
			}
			if (event.approval) upsert(ownApprovals(), event.approval, "approval_id");
			if (event.question) {
				if (event.question.request_id !== event.request_id) throw new Error("stream_question_mismatch");
				upsert(ownQuestions(), event.question, "question_id");
			}
			if (event.preview) {
				const preview = event.preview;
				seq(preview.preview_seq);
				const receipt = requests.find((row) => row.request_id === preview.request_id);
				const old = previews.find((item) => item.request_id === preview.request_id);
				if (
					previewMatches(preview, receipt) &&
					(!old || old.generation !== preview.generation || old.run_id !== preview.run_id || seq(preview.preview_seq) > seq(old.preview_seq))
				) {
					upsert(ownPreviews(), preview, "request_id");
				}
			}
			if (event.kind === "message" && event.message) {
				const filteredPreviews = filterIfNeeded(previews, (item) => item.request_id !== event.request_id);
				if (filteredPreviews !== previews) {
					previews = filteredPreviews;
					previewsChanged = true;
				}
				const targetEvents = filterIfNeeded(
					events,
					(old) => old.kind !== "message" || old.request_id !== event.request_id || old.message?.key !== event.message?.key,
				);
				if (targetEvents !== events) {
					events = targetEvents;
					eventsChanged = true;
				}
				ownEvents().push(event);
			}
			if (event.kind === "effect") {
				const value: unknown = JSON.parse(event.text);
				if (isRecord(value) && typeof value.resource_clean === "boolean" && value.session_id === binding.session_id)
					upsert(ownEffects(), parseContract("EffectHold", value), "call_id");
			}
			if (event.kind === "cleanup") {
				try {
					const proof: unknown = JSON.parse(event.text);
					if (isRecord(proof)) {
						if (proof.state === "blocked") state = "blocked";
						if (proof.state === "clean" && typeof proof.proof_id === "string" && proof.proof_id && proof.session_id === binding.session_id) {
							let updated = false;
							const nextEffects = effects.map((effect) => {
								if (effect.request_id === event.request_id && !effect.resource_clean) {
									updated = true;
									return { ...effect, resource_clean: true };
								}
								return effect;
							});
							if (updated) {
								effects = nextEffects;
								effectsChanged = true;
							}
						}
					}
				} catch {
					/* Textual diagnostics are retained in the execution record. */
				}
			}
			if (event.kind === "status" && event.text.startsWith("blocked:")) state = "blocked";
			if (event.kind === "status" && event.text === "stopping") state = "stopping";
			if (["tool", "cleanup", "effect", "children"].includes(event.kind)) ownEvents().push(event);
		}
		currentSeq = batch.seq;
		cursor = number;
	}

	let pending = previous.pending;
	let nextWakeMs = previous.next_wake_ms;
	if (requestsChanged || effectsChanged) {
		const pendingIds = new Set(requests.filter((row) => !settled.has(row.status)).map((row) => row.request_id));
		for (const effect of effects) if ((!effect.reconciled || !effect.resource_clean) && effect.request_id) pendingIds.add(effect.request_id);
		pending = pendingIds.size;
		const wakes = requests.filter((row) => row.status === "waiting_time" && row.not_before_ms).map((row) => row.not_before_ms ?? 0);
		nextWakeMs = wakes.length ? Math.min(...wakes) : 0;
	}

	const next: Snapshot = {
		...previous,
		seq: currentSeq,
		state,
		requests,
		events,
		approvals,
		previews,
		effects,
		questions,
		pending,
		next_wake_ms: nextWakeMs,
	};
	return trim(next, {
		requestsChanged,
		effectsChanged,
		approvalsChanged,
		questionsChanged,
		previewsChanged,
		eventsChanged,
	});
}
