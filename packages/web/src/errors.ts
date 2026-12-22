import type { Locale } from "./locale.ts";
import type { MessageKey } from "./strings.ts";
import { translate } from "./strings.ts";

const ERROR_KEYS: Readonly<Record<string, MessageKey>> = {
	not_found: "error.notFound", ENOENT: "error.notFound",
	permission_denied: "error.permission", EACCES: "error.permission", EPERM: "error.permission",
	not_directory: "error.notDirectory", ENOTDIR: "error.notDirectory",
	is_directory: "error.isDirectory", EISDIR: "error.isDirectory",
	not_observed: "error.readFirst", stale_version: "error.changed",
	not_supported: "error.unsupported", invalid: "error.invalid",
	unsupported_image: "error.unsupported", unknown: "error.execution",
	tool_unavailable: "error.toolUnavailable", invalid_arguments: "error.arguments",
	invalid_structured_output: "error.resultFormat", blocked: "error.blocked",
	aborted: "error.stopped", abandoned: "error.notStarted", interrupted: "error.interrupted",
	orphaned: "error.cannotResume", faulted: "error.execution",
	timeout: "error.timeout", ETIMEDOUT: "error.timeout", ERR_TIMED_OUT: "error.timeout",
	ECONNREFUSED: "error.connectionRefused", ERR_CONNECTION_REFUSED: "error.connectionRefused",
	ECONNRESET: "error.connectionLost", ERR_CONNECTION_RESET: "error.connectionLost",
	stale_stream_binding: "error.connectionLost",
	ENOTFOUND: "error.address", ERR_NAME_NOT_RESOLVED: "error.address",
	ERR_INTERNET_DISCONNECTED: "error.offline",
	invalid_api_key: "error.credentials", authentication_error: "error.credentials",
	rate_limit_exceeded: "error.rateLimit", context_length_exceeded: "error.contextLimit",
	insufficient_quota: "error.quota", model_not_found: "error.modelUnavailable",
	/* Session and host lifecycle codes: the host answered, but this window cannot attach or the
	   worker is still coming up. They reach the unavailable screen and the toast layer as codes. */
	startup_timeout: "error.sessionStartTimeout",
	supervisor_startup_timeout: "error.sessionStartTimeout",
	local_host_start_timeout: "error.sessionStartTimeout",
	stream_timeout: "error.connectionLost",
	supervisor_startup_failed: "error.sessionStartFailed",
	local_host_start_failed: "error.sessionStartFailed",
	local_host_unavailable: "error.sessionStartFailed",
	worker_unavailable: "error.sessionStartFailed",
	worker_process_exited: "error.sessionStartFailed",
	local_host_not_ready: "error.hostStarting",
	worker_restart_budget_exhausted: "error.sessionRestartExhausted",
	worker_blocked: "error.sessionBlocked",
	diagnostic_worker_unavailable: "error.sessionWorkerUnavailable",
	execution_blocked: "error.executionBlocked",
	worker_busy: "error.sessionBusy",
	local_host_busy: "error.sessionBusy",
	execution_cleanup_pending: "error.cleanupPending",
	worker_retirement_pending: "error.cleanupPending",
	worker_retirement_unproven: "error.cleanupPending",
	worker_fence_pending: "error.cleanupPending",
	runtime_recovering: "error.runtimeRecovering",
	host_stopping: "error.runtimeRecovering",
	worker_stopping: "error.runtimeRecovering",
	worker_identity_mismatch: "error.runtimeRecovering",
	worker_identity_conflict: "error.runtimeRecovering",
	worker_still_owns_session: "error.runtimeRecovering",
	supervisor_retirement_pending: "error.runtimeRecovering",
	attachment_capacity: "error.attachmentCapacity",
	worker_capacity: "error.attachmentCapacity",
	stale_client_binding: "error.staleBinding",
	connection_not_restored: "error.connectionNotRestored",
	host_upgrade_required: "error.unsupported",
	/* Client-side internal codes: transport, persistence, and UI controllers throw machine codes so
	   presentation localizes them into the active interface language. */
	connect_backend_first: "error.connectBackendFirst",
	session_connecting: "error.sessionConnecting",
	container_already_mounted: "error.containerAlreadyMounted",
	mount_unavailable: "error.mountUnavailable",
	job_not_found: "error.jobNotFound",
	invalid_model_selection: "error.invalidModelSelection",
	history_session_mismatch: "error.historySessionMismatch",
	history_cursor_stalled: "error.historyCursorStalled",
	terminal_ownership_mismatch: "error.terminalOwnershipMismatch",
	workspace_unavailable: "error.workspaceUnavailable",
	terminal_load_failed: "error.terminalLoadFailed",
	terminal_interface_mismatch: "error.terminalInterfaceMismatch",
	pending_payload_open_failed: "error.pendingPayloadOpenFailed",
	pending_payload_read_failed: "error.pendingPayloadReadFailed",
	pending_payload_missing: "error.pendingPayloadMissing",
	pending_payload_save_failed: "error.pendingPayloadSaveFailed",
	terminal_pending_corrupted: "error.terminalPendingCorrupted",
	terminal_input_pending: "error.terminalInputPending",
	terminal_queue_full: "error.terminalQueueFull",
	terminal_input_unknown: "error.terminalInputUnknown",
	write_payload_mismatch: "error.writePayloadMismatch",
	write_id_mismatch: "error.writeIdMismatch",
	write_record_corrupted: "error.writeRecordCorrupted",
	write_other_scope: "error.writeOtherScope",
	write_target_mismatch: "error.writeTargetMismatch",
	write_body_mismatch: "error.writeBodyMismatch",
	write_wait_reconnect: "error.writeWaitReconnect",
	write_still_running: "error.writeStillRunning",
	write_branch_receipt_mismatch: "error.writeBranchReceiptMismatch",
	write_receipt_mismatch: "error.writeReceiptMismatch",
	host_identity_mismatch: "error.hostIdentityMismatch",
	host_changed: "error.hostChanged",
	session_binding_mismatch: "error.sessionBindingMismatch",
	stream_frame_too_large: "error.streamFrameTooLarge",
	stream_invalid_seq: "error.streamInvalidSeq",
	stream_binding_mismatch: "error.streamBindingMismatch",
	stream_snapshot_mismatch: "error.streamSnapshotMismatch",
	stream_snapshot_regression: "error.streamSnapshotRegression",
	stream_resync_required: "error.streamResyncRequired",
	stream_batch_invalid: "error.streamBatchInvalid",
	stream_gap: "error.streamGap",
	stream_receipt_mismatch: "error.streamReceiptMismatch",
	stream_question_mismatch: "error.streamQuestionMismatch",
};

/** Known codes have page copy; unknown provider and extension messages remain useful as written. */
export function errorCodeCopy(locale: Locale, code: string): string | undefined {
	return Object.hasOwn(ERROR_KEYS, code) ? translate(locale, ERROR_KEYS[code]!) : undefined;
}

/** Lifecycle codes we did not enumerate still read as prose, never as the wire name. */
const LIFECYCLE_CODE = /^(?:supervisor|worker|local_host|host)_[a-z0-9_]+$/u;

/** Only recognize error envelopes. Never rewrite commands, file contents, or ordinary tool output. */
export function errorMessageCopy(locale: Locale, message: string): string {
	const bare = errorCodeCopy(locale, message);
	if (bare !== undefined) return bare;
	if (LIFECYCLE_CODE.test(message)) return translate(locale, "error.runtimeRecovering");
	if (["Request was aborted", "Operation aborted", "Command aborted"].includes(message)) return translate(locale, "error.stopped");
	/* A failed local fetch reaches the page as a transport TypeError, not an error envelope. The
	   host is the same-machine service, so read it as an interrupted service connection. */
	if (/^(?:Failed to fetch|NetworkError when attempting to fetch resource\.|Load failed|fetch failed|network error)$/iu.test(message.trim())) return translate(locale, "error.connectionLost");
	if (message === "No model is configured") return translate(locale, "error.noModel");
	if (message === "no credentials") return translate(locale, "error.credentials");
	if (message === "Read the existing file before replacing it") return translate(locale, "error.readFirst");
	if (message === "Another writer created the file; read it before replacing it") return translate(locale, "error.changed");
	if (message.startsWith("contract_unsupported_type:"))
		return translate(locale, "error.contractUnsupportedType", { type: message.slice("contract_unsupported_type:".length) });
	if (message.startsWith("contract_response_invalid:"))
		return translate(locale, "error.contractResponseInvalid", { name: message.slice("contract_response_invalid:".length) });
	if (message.startsWith("contract_request_invalid:"))
		return translate(locale, "error.contractRequestInvalid", { operation: message.slice("contract_request_invalid:".length) });
	if (message.startsWith("missing_request_path:"))
		return translate(locale, "error.missingRequestPath", { key: message.slice("missing_request_path:".length) });
	const envelope = /^(?:\d{3}\s+)?(\{[\s\S]*\})$/u.exec(message);
	if (envelope !== null) {
		try {
			const parsed: unknown = JSON.parse(envelope[1]!);
			if (parsed !== null && typeof parsed === "object" && "error" in parsed && parsed.error !== null && typeof parsed.error === "object") {
				const error = parsed.error as Record<string, unknown>;
				const copy = typeof error.code === "string" ? errorCodeCopy(locale, error.code) : undefined;
				const typed = copy ?? (typeof error.type === "string" ? errorCodeCopy(locale, error.type) : undefined);
				if (typed !== undefined) {
					const detail = typeof error.message === "string" ? errorMessageCopy(locale, error.message) : "";
					return detail.length === 0 || detail === typed ? typed : `${typed}: ${detail}`;
				}
			}
		} catch {
			// Malformed or unfamiliar provider output remains intact.
		}
	}
	let match = /^Could not edit file: ([\s\S]+)\. Error code: ([a-z_]+)\.$/u.exec(message);
	if (match) return translate(locale, "error.editFile", { path: match[1]!, reason: errorCodeCopy(locale, match[2]!) ?? match[2]! });
	match = /^Model (.+) is not available$/u.exec(message);
	if (match) return `${translate(locale, "error.modelUnavailable")}: ${match[1]}`;
	match = /^Command timed out after ([\d.]+) seconds$/u.exec(message);
	if (match) return translate(locale, "error.commandTimeout", { seconds: match[1]! });
	match = /^(.+) changed since it was read; read it again$/u.exec(message);
	if (match) return `${translate(locale, "error.changed")}: ${match[1]}`;
	match = /^Read (.+) before editing it$/u.exec(message);
	if (match) return `${translate(locale, "error.readFirst")}: ${match[1]}`;
	// Node retains the affected paths after the operation name (including rename destinations).
	return message.replace(/^((?:[^'"\n/:]+[:：]\s+)?)(ENOENT|EACCES|EPERM|ENOTDIR|EISDIR|ECONNREFUSED|ECONNRESET|ENOTFOUND|ETIMEDOUT): ([^\n]+)/u, (original, prefix: string, code: string, detail: string) => {
		const copy = errorCodeCopy(locale, code);
		if (copy === undefined) return original;
		const path = detail.indexOf("'");
		return `${prefix}${copy}: ${path < 0 ? detail : detail.slice(path)}`;
	});
}

/**
 * An API error envelope carries a wire code and an internal message. Prefer the code's page copy so
 * internal reasons (for example `storage_failure` behind `execution_blocked`) stay off the page.
 */
export function apiErrorMessageCopy(locale: Locale, code: string, message: string): string {
	return errorCodeCopy(locale, code) ?? errorMessageCopy(locale, message);
}

/** Harness remarks are structured separately from the tool's own stdout and returned data. */
export function toolDiagnosticCopy(locale: Locale, code: string | undefined, message: string): string {
	let match = /^Full output: ([\s\S]+)$/u.exec(message);
	if (code === "full_output" && match) return translate(locale, "tool.fullOutput", { path: match[1]! });
	match = /^Command exited with code (-?\d+)$/u.exec(message);
	if (code === "exit_code" && match) return translate(locale, "tool.commandFailed", { code: match[1]! });
	match = /^Output truncated(?: to its (?:beginning|end))?: (\d+) lines, (\d+) bytes dropped$/u.exec(message);
	if (code === "truncated" && match) return translate(locale, "tool.outputTruncated", { lines: match[1]!, bytes: match[2]! });
	match = /^Showing lines (\d+)-(\d+) of (\d+)(?: \((.+) limit\))?\. Use offset=(\d+) to continue\.$/u.exec(message);
	if (code === "truncated" && match) return translate(locale, "tool.readSlice", { first: match[1]!, last: match[2]!, total: match[3]!, limit: match[4] === undefined ? "" : ` · ${match[4]}`, next: match[5]! });
	match = /^(\d+) more lines in file\. Use offset=(\d+) to continue\.$/u.exec(message);
	if (code === undefined && match) return translate(locale, "tool.readMore", { count: match[1]!, next: match[2]! });
	match = /^(.+) changed during reading\. Read a stable version before editing or replacing it\.$/u.exec(message);
	if (code === "file_changed" && match) return translate(locale, "tool.fileChanged", { path: match[1]! });
	const human = errorMessageCopy(locale, message);
	if (human !== message) return human;
	const copy = code === undefined ? undefined : errorCodeCopy(locale, code);
	if (copy === undefined) return message;
	if (code === "blocked" && message.startsWith("Tool call blocked: ")) return `${copy}: ${errorMessageCopy(locale, message.slice("Tool call blocked: ".length))}`;
	// These fixed harness notices add no operation detail beyond the card's tool name and arguments.
	if ((code === "tool_unavailable" && /^Tool .+ is not available$/u.test(message))
		|| (code === "aborted" && /^Tool .+ was aborted$/u.test(message))
		|| (code === "abandoned" && /^Tool .+ was not started: its caller ended with a restart$/u.test(message))
		|| (code === "interrupted" && /^Tool .+ was interrupted(?: by a restart)? and may have partially run$/u.test(message))) return copy;
	return `${copy}: ${message}`;
}
