import { randomUUID } from "node:crypto";
import {
	CURRENT_SESSION_VERSION,
	buildContextEntries as piBuildContextEntries,
	buildSessionContext as piBuildSessionContext,
	buildSessionProjection as piBuildSessionProjection,
} from "@earendil-works/pi-coding-agent";

/**
 * ReadonlySessionManager backed by the host-provided SQLite -> Pi SessionSnapshot.
 * Mirrors optimistic local mutations (appendEntry, setLabel, setSessionName, appendUsage)
 * synchronously so Pi extension getters never need to await RPC mid-handler.
 */
export class HostSessionManager {
	constructor({ sessionId = "", cwd = process.cwd(), sessionDir = "", sessionFile = undefined, snapshot = null } = {}) {
		this._sessionId = sessionId || randomUUID();
		this._cwd = cwd;
		this._sessionDir = sessionDir;
		this._sessionFile = sessionFile;
		this._header = {
			type: "session",
			version: CURRENT_SESSION_VERSION,
			id: this._sessionId,
			timestamp: new Date().toISOString(),
			cwd: this._cwd,
		};
		this._entries = [];
		this._byId = new Map();
		this._labelsById = new Map();
		this._labelTimestampsById = new Map();
		this._leafId = null;
		this._sessionName = undefined;

		if (snapshot) {
			this.applySnapshot(snapshot);
		}
	}

	applySnapshot(snapshot) {
		if (!snapshot || typeof snapshot !== "object") return;

		if (typeof snapshot.sessionId === "string" && snapshot.sessionId.length > 0) {
			this._sessionId = snapshot.sessionId;
		}
		if (typeof snapshot.cwd === "string" && snapshot.cwd.length > 0) {
			this._cwd = snapshot.cwd;
		}
		if (typeof snapshot.sessionDir === "string") {
			this._sessionDir = snapshot.sessionDir;
		}
		if (snapshot.sessionFile !== undefined) {
			this._sessionFile = snapshot.sessionFile ?? undefined;
		}
		if (snapshot.header && typeof snapshot.header === "object") {
			this._header = {
				type: "session",
				version: snapshot.header.version ?? CURRENT_SESSION_VERSION,
				id: snapshot.header.id ?? this._sessionId,
				timestamp: snapshot.header.timestamp ?? new Date().toISOString(),
				cwd: snapshot.header.cwd ?? this._cwd,
				...(snapshot.header.parentSession ? { parentSession: snapshot.header.parentSession } : {}),
			};
			this._sessionId = this._header.id;
		} else {
			this._header = {
				type: "session",
				version: CURRENT_SESSION_VERSION,
				id: this._sessionId,
				timestamp: this._header?.timestamp ?? new Date().toISOString(),
				cwd: this._cwd,
			};
		}

		this._entries = [];
		this._byId.clear();
		this._labelsById.clear();
		this._labelTimestampsById.clear();
		this._leafId = null;
		this._sessionName = undefined;

		const rawEntries = Array.isArray(snapshot.entries) ? snapshot.entries : [];
		for (const entry of rawEntries) {
			if (!entry || typeof entry !== "object") continue;
			if (entry.type === "session") {
				this._header = entry;
				this._sessionId = entry.id ?? this._sessionId;
				continue;
			}
			const cloned = structuredClone(entry);
			this._entries.push(cloned);
			if (cloned.id) {
				this._byId.set(cloned.id, cloned);
				this._leafId = cloned.id;
			}
			if (cloned.type === "label" && cloned.targetId) {
				if (cloned.label) {
					this._labelsById.set(cloned.targetId, cloned.label);
					this._labelTimestampsById.set(cloned.targetId, cloned.timestamp ?? new Date().toISOString());
				} else {
					this._labelsById.delete(cloned.targetId);
					this._labelTimestampsById.delete(cloned.targetId);
				}
			} else if (cloned.type === "session_info") {
				const trimmed = typeof cloned.name === "string" ? cloned.name.trim() : "";
				this._sessionName = trimmed.length > 0 ? trimmed : undefined;
			}
		}

		if (snapshot.labels && typeof snapshot.labels === "object") {
			for (const [targetId, label] of Object.entries(snapshot.labels)) {
				if (typeof label === "string" && label.length > 0) {
					this._labelsById.set(targetId, label);
				} else {
					this._labelsById.delete(targetId);
				}
			}
		}

		if (snapshot.leafId !== undefined) {
			this._leafId = snapshot.leafId;
		}
		if (snapshot.sessionName !== undefined) {
			const trimmed = typeof snapshot.sessionName === "string" ? snapshot.sessionName.trim() : "";
			this._sessionName = trimmed.length > 0 ? trimmed : undefined;
		}
	}

	/**
	 * Incremental metadata update (e.g. from `state.changed` `session.active`).
	 * NEVER clears `_entries`, `_byId`, `_labelsById`, or `_leafId`.
	 */
	updateMetadata(meta) {
		if (!meta || typeof meta !== "object") return;

		const sid = typeof meta.sessionId === "string" && meta.sessionId.length > 0
			? meta.sessionId
			: (typeof meta.session_id === "string" && meta.session_id.length > 0 ? meta.session_id : undefined);
		if (sid) {
			this._sessionId = sid;
			if (this._header && typeof this._header === "object") {
				this._header = { ...this._header, id: sid };
			}
		}

		const cwd = typeof meta.cwd === "string" && meta.cwd.length > 0
			? meta.cwd
			: (typeof meta.folder === "string" && meta.folder.length > 0 ? meta.folder : undefined);
		if (cwd) {
			this._cwd = cwd;
			if (this._header && typeof this._header === "object") {
				this._header = { ...this._header, cwd };
			}
		}

		if (typeof meta.sessionDir === "string") {
			this._sessionDir = meta.sessionDir;
		}
		if (meta.sessionFile !== undefined) {
			this._sessionFile = meta.sessionFile ?? undefined;
		}

		const rawName = meta.sessionName !== undefined ? meta.sessionName : meta.title;
		if (rawName !== undefined) {
			const trimmed = typeof rawName === "string" ? rawName.trim() : "";
			this._sessionName = trimmed.length > 0 ? trimmed : undefined;
		}
	}

	/**
	 * Optimistic local append for custom entries so synchronous reads see writes immediately.
	 */
	recordLocalCustomEntry(customType, data, explicitId = undefined) {
		const id = explicitId || this._generateEntryId();
		const entry = {
			type: "custom",
			id,
			parentId: this._leafId,
			timestamp: new Date().toISOString(),
			customType,
			...(data !== undefined ? { data } : {}),
		};
		this._entries.push(entry);
		this._byId.set(id, entry);
		this._leafId = id;
		return entry;
	}

	recordLocalCustomMessage(message, explicitId = undefined) {
		const id = explicitId || this._generateEntryId();
		const entry = {
			type: "custom_message",
			id,
			parentId: this._leafId,
			timestamp: new Date().toISOString(),
			customType: message.customType,
			content: message.content,
			display: Boolean(message.display),
			...(message.details !== undefined ? { details: message.details } : {}),
		};
		this._entries.push(entry);
		this._byId.set(id, entry);
		this._leafId = id;
		return entry;
	}

	recordLocalUsage(record, explicitId = undefined) {
		const id = explicitId || this._generateEntryId();
		const entry = {
			type: "usage",
			id,
			parentId: this._leafId,
			timestamp: new Date().toISOString(),
			kind: record.kind,
			provider: record.provider,
			model: record.model,
			usage: record.usage,
			...(record.note !== undefined ? { note: record.note } : {}),
		};
		this._entries.push(entry);
		this._byId.set(id, entry);
		this._leafId = id;
		return entry;
	}

	recordLocalLabel(targetId, label) {
		const timestamp = new Date().toISOString();
		const id = this._generateEntryId();
		const entry = {
			type: "label",
			id,
			parentId: this._leafId,
			timestamp,
			targetId,
			label: label ?? undefined,
		};
		this._entries.push(entry);
		this._byId.set(id, entry);
		this._leafId = id;
		if (label) {
			this._labelsById.set(targetId, label);
			this._labelTimestampsById.set(targetId, timestamp);
		} else {
			this._labelsById.delete(targetId);
			this._labelTimestampsById.delete(targetId);
		}
		return entry;
	}

	recordLocalSessionName(name) {
		const trimmed = typeof name === "string" ? name.trim() : "";
		this._sessionName = trimmed.length > 0 ? trimmed : undefined;
		const id = this._generateEntryId();
		const entry = {
			type: "session_info",
			id,
			parentId: this._leafId,
			timestamp: new Date().toISOString(),
			name: this._sessionName,
		};
		this._entries.push(entry);
		this._byId.set(id, entry);
		this._leafId = id;
		return entry;
	}

	_generateEntryId() {
		for (let i = 0; i < 100; i++) {
			const candidate = randomUUID().slice(0, 8);
			if (!this._byId.has(candidate)) return candidate;
		}
		return randomUUID();
	}

	// ========================================================================
	// ReadonlySessionManager interface (Pi 1.12.0)
	// ========================================================================

	getCwd() {
		return this._cwd;
	}

	getSessionDir() {
		return this._sessionDir;
	}

	getSessionId() {
		return this._sessionId;
	}

	getSessionFile() {
		return this._sessionFile;
	}

	getLeafId() {
		return this._leafId;
	}

	getLeafEntry() {
		return this._leafId ? this._byId.get(this._leafId) : undefined;
	}

	getEntry(id) {
		return this._byId.get(id);
	}

	getLabel(id) {
		return this._labelsById.get(id);
	}

	getHeader() {
		return this._header;
	}

	getEntries() {
		return this._entries.slice();
	}

	getSessionName() {
		return this._sessionName;
	}

	getBranch(fromId = undefined) {
		const startId = fromId === undefined ? this._leafId : fromId;
		if (!startId) return [];
		const path = [];
		const visited = new Set();
		let current = this._byId.get(startId);
		while (current && !visited.has(current.id)) {
			visited.add(current.id);
			path.push(current);
			current = current.parentId ? this._byId.get(current.parentId) : undefined;
		}
		path.reverse();
		return path;
	}

	getTree() {
		const nodeMap = new Map();
		const roots = [];

		for (const entry of this._entries) {
			const label = this._labelsById.get(entry.id);
			const labelTimestamp = this._labelTimestampsById.get(entry.id);
			nodeMap.set(entry.id, {
				entry,
				children: [],
				...(label !== undefined ? { label } : {}),
				...(labelTimestamp !== undefined ? { labelTimestamp } : {}),
			});
		}

		for (const entry of this._entries) {
			const node = nodeMap.get(entry.id);
			if (entry.parentId && nodeMap.has(entry.parentId)) {
				nodeMap.get(entry.parentId).children.push(node);
			} else {
				roots.push(node);
			}
		}

		return roots;
	}

	buildContextEntries(leafId = undefined) {
		const target = leafId === undefined ? this._leafId : leafId;
		return piBuildContextEntries(this._entries, target, this._byId);
	}

	buildSessionProjection(leafId = undefined) {
		const target = leafId === undefined ? this._leafId : leafId;
		return piBuildSessionProjection(this._entries, target, this._byId);
	}

	buildSessionContext(leafId = undefined) {
		const target = leafId === undefined ? this._leafId : leafId;
		return piBuildSessionContext(this._entries, target, this._byId);
	}
}
