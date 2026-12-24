// Shared status glyphs for delegation links and the subagent tree.

import type { ConversationInfo } from "@earendil-works/pi-roam/v1/sessions";
import { CheckIcon, ErrorIcon, SmartToyIcon, StopCircleIcon, useMessages } from "@earendil-works/pi-roam/v1/web";
import { WorkingMark } from "@earendil-works/pi-roam/v1/web/transcript";
import { type Group, groupOf } from "./agents.ts";
import { messages } from "./messages.ts";
import styles from "./subagents.module.css";

type State = Group | "stopped";

export function stateOf(row: ConversationInfo): State {
	return row.run.kind === "stopped" ? "stopped" : groupOf(row);
}

const labels = { running: "groupRunning", done: "groupDone", failed: "groupFailed", stopped: "stopped" } as const;

/** A missing report is distinct from a completed run, e.g. after archiving a conversation. */
export function AgentMark({ state }: { readonly state?: State }) {
	const { t } = useMessages(messages);
	if (state === undefined) return <SmartToyIcon aria-hidden className={styles.mark} />;
	const label = t(labels[state]);
	return (
		<span className={styles.mark} data-agent-state={state} role="img" aria-label={label} title={label}>
			{state === "running" ? (
				<WorkingMark working />
			) : state === "failed" ? (
				<ErrorIcon aria-hidden />
			) : state === "stopped" ? (
				<StopCircleIcon aria-hidden />
			) : (
				<CheckIcon aria-hidden />
			)}
		</span>
	);
}
