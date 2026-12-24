// A spawn is a standalone line opening the conversation it resolved. Other subagent actions
// share the script's run line, even when a script acts on many subagents.

import type { ConversationKey } from "@earendil-works/pi-roam/v1/harness";
import { ChevronRightIcon, useMessages } from "@earendil-works/pi-roam/v1/web";
import { useSessionAgent } from "@earendil-works/pi-roam/v1/web/sessions";
import { type ItemCall, type ToolCard, useOpenConversation } from "@earendil-works/pi-roam/v1/web/transcript";
import { AgentMark, stateOf } from "./agent-mark.tsx";
import { wordsOf } from "./card-words.ts";
import { messages } from "./messages.ts";
import styles from "./subagents.module.css";

/** The card of the subagent tools but spawn (see the file's head): their run's line names the subagent. */
export const subagentCard: ToolCard = {
	describe: (call) => {
		const { verb, name } = wordsOf(call);
		return { kind: "agent", verb, object: name };
	},
	running: (call) => {
		const { running, name } = wordsOf(call);
		return { kind: "agent", verb: running, object: name };
	},
	summary: (count, place) => ({ message: messages.message("calls", count, place), count }),
};

/** The spawn tool's card: a row of its own, its item the subagent it started (see the file's head). */
export const spawnCard: ToolCard = {
	...subagentCard,
	standalone: true,
	liveItem: (call) => resolved(call) !== undefined,
	item: ({ call }) => <Spawned call={call} />,
};

/** Prefer the recorded identity, even after archival or reuse of the name. Only legacy calls need a name lookup. */
function Spawned({ call }: { readonly call: ItemCall }) {
	const { name: recorded } = wordsOf(call);
	const hold = useSessionAgent(call.session, NAMED_READ);
	const { t } = useMessages(messages);
	const open = useOpenConversation();
	const id = resolved(call);
	const row =
		hold.kind === "ready"
			? hold.held.data.subagents.rows.find((agent) =>
					id === undefined ? agent.name === recorded : agent.conversation === id,
				)
			: undefined;
	// Code mode can truncate the recorded arguments before the name. A known
	// conversation is still a usable link, even after it leaves the roster.
	const conversation = id ?? row?.conversation;
	const name = row?.name ?? recorded ?? t("tabTitle");
	const content = (
		<>
			<span>{t("itemStarted")}</span>
			<AgentMark state={row && stateOf(row)} />
			<span className={styles.cut}>{name}</span>
		</>
	);
	if (open === undefined || conversation === undefined)
		return (
			<span className={styles.card} data-subagent-card={name}>
				{content}
			</span>
		);
	return (
		<button
			type="button"
			className={styles.card}
			data-subagent-card={name}
			data-subagent-card-open={name}
			onClick={() => open(conversation)}
			title={t("openAgent", name)}
		>
			{content}
			<ChevronRightIcon aria-hidden className={styles.chevron} />
		</button>
	);
}

/** What a spawn's card reads of A: its subagents not archived (one hold the page shares). */
const NAMED_READ = ["subagents"] as const;

/**
 * The conversation the call resolved: its subject's (a settled script's call keeps only that), else its result's
 * details' (a running script's), once registration succeeded.
 */
function resolved(call: ItemCall): ConversationKey | undefined {
	// Stored with the result: read as unknown.
	const kept = call.subject?.conversation;
	if (typeof kept === "string") return kept as ConversationKey;
	const conversation = (call.details as { readonly conversation?: unknown } | null | undefined)?.conversation;
	return typeof conversation === "string" ? (conversation as ConversationKey) : undefined;
}
