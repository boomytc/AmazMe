// Shared schemas, messages, and remote contracts (RewindSession, SiblingCopy) for pi.rewind.

import {
	arr,
	bool,
	int,
	method,
	nul,
	obj,
	oneOf,
	opt,
	Server,
	Session,
	SessionId,
	type Static,
	str,
	union,
} from "@earendil-works/pi-roam/v1";
import { ConversationKey, Location, ModelChoice } from "@earendil-works/pi-roam/v1/harness";
import { rewindPlugin } from "./plugin.ts";

export const messages = rewindPlugin.messages({
	en: {
		commandTitle: "Rewind / Branches…",
		commandSearchRewind: "rewind undo checkpoint branch timeline",
		commandSearchChinese: "回退 撤回 分支 时间线 编辑 重发",
	},
});

export const CheckpointSummary = obj({
	id: str(),
	treeHash: str(),
	createdAt: int(),
	folder: str(),
	toolName: str(),
});
export type CheckpointSummary = Static<typeof CheckpointSummary>;

export const BranchGroup = obj({
	index: int(),
	total: int(),
	conversations: arr(ConversationKey),
});
export type BranchGroup = Static<typeof BranchGroup>;

export const TurnInfo = obj({
	index: int(),
	userEntryId: int(),
	beforeEntryId: union([int(), nul()]),
	afterEntryId: int(),
	text: str(),
	hasAttachments: bool(),
	timestamp: int(),
	answerEntryId: union([int(), nul()]),
	answerKey: union([str(), nul()]),
	answerPreview: str(),
	fileBarrier: bool(),
	checkpoint: union([CheckpointSummary, nul()]),
	forkGroup: union([BranchGroup, nul()]),
});
export type TurnInfo = Static<typeof TurnInfo>;

export const BranchInfo = obj({
	conversation: ConversationKey,
	parentConversation: union([ConversationKey, nul()]),
	forkedAt: union([int(), nul()]),
	turnCount: int(),
	firstDiffPreview: str(),
	lastPreview: str(),
	createdAt: int(),
});
export type BranchInfo = Static<typeof BranchInfo>;

export const RewindSnapshot = obj({
	conversation: ConversationKey,
	turns: arr(TurnInfo),
	branches: arr(BranchInfo),
	hasUndoBackup: bool(),
	gitRepo: bool(),
	busy: bool(),
});
export type RewindSnapshot = Static<typeof RewindSnapshot>;

export const RestoreFileDiff = obj({
	path: str(),
	status: oneOf("modified", "added", "deleted"),
	added: int(),
	deleted: int(),
});
export type RestoreFileDiff = Static<typeof RestoreFileDiff>;

export const RestorePreview = obj({
	currentTree: str(),
	checkpointId: str(),
	folder: str(),
	files: arr(RestoreFileDiff),
	clean: bool(),
});
export type RestorePreview = Static<typeof RestorePreview>;

export const SiblingCopy = rewindPlugin.remote("sibling-copy", {
	version: 1,
	params: { source: SessionId, target: SessionId },
	hostAddress: () => Server(),
	admission: obj({}),
	state: {},
	methods: {
		copy: method(obj({ conversation: ConversationKey, at: int({ min: 1 }) }), obj({ count: int() })),
	},
});

export const RewindSession = rewindPlugin.remote("session", {
	version: 1,
	params: { session: SessionId },
	hostAddress: ({ session }) => Session({ session }),
	admission: obj({}),
	state: {},
	methods: {
		describeFork: method(
			obj({ conversation: ConversationKey, at: int({ min: 1 }) }),
			obj({
				model: union([ModelChoice, nul()]),
				location: union([Location, nul()]),
			}),
		),
		historyPage: method(
			obj({
				conversation: ConversationKey,
				at: int({ min: 1 }),
				from: int({ min: 1 }),
			}),
			obj({ rows: str() }),
		),
		importHistory: method(obj({ chunks: arr(str()) }), obj({ count: int() })),
		snapshot: method(obj({ conversation: ConversationKey }), RewindSnapshot),
		previewRestore: method(obj({ checkpointId: str({ min: 1 }) }), RestorePreview),
		prepareBranch: method(
			obj({
				conversation: ConversationKey,
				userEntryId: int({ min: 1 }),
				resend: opt(bool()),
				expectedTree: opt(str({ min: 1 })),
				atEntryId: union([int({ min: 1 }), nul()]),
				restoreCheckpointId: opt(str({ min: 1 })),
			}),
			obj({
				conversation: ConversationKey,
				restoredFiles: int(),
			}),
		),
		submitToBranch: method(
			obj({
				conversation: ConversationKey,
				text: str({ min: 1 }),
			}),
			obj({ ok: bool() }),
		),
		undoFileRestore: method(obj({}), obj({ restoredFiles: int(), folder: str() })),
	},
	ticks: {
		read: { gives: ["snapshot"] },
		send: { gives: ["submitToBranch"] },
		stop: { gives: ["snapshot"] },
		configure: {
			gives: [
				"snapshot",
				"previewRestore",
				"describeFork",
				"historyPage",
				"importHistory",
				"prepareBranch",
				"undoFileRestore",
			],
		},
	},
});
