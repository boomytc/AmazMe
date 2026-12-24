// A coordinator contributes tools behind the same Use check as ordinary subagent calls.
// Only serializable routing data lives in a carrier. Hooks bind to the current worker after a restart.
import type { Context, JsonValue, RegistryValue, Static, TableItem } from "@earendil-works/pi-roam/v1";
import type { ConversationKey, DrawnEntry, InputAuthor, ModelChoice } from "@earendil-works/pi-roam/v1/harness";
import type { ConversationId, ToolExecutionApi, Tx } from "@earendil-works/pi-roam/v1/worker";
import type { CodeModeTool, OpenHarness, SessionSettings } from "@earendil-works/pi-roam/v1/worker/harness";
import type { PlaceInput } from "@earendil-works/pi-roam/v1/worker/sessions";
import type { Handoff } from "./handoff.ts";
import type { Outcome } from "./outcome.ts";
import { subagentsPlugin } from "./plugin.ts";

export type { Outcome };
export { SUBAGENTS_NAMESPACE } from "./names.ts";
export type Delivery = { owner: string; token: JsonValue };
export type AgentRuntime = {
	readonly sources: {
		readonly settings: RegistryValue<SessionSettings | undefined | null>;
		readonly harness: RegistryValue<OpenHarness | undefined>;
	};
	enabled(): boolean;
	enqueue(
		tx: Tx,
		owner: ConversationId,
		request: { to: ConversationId; name: string; text: string; author: InputAuthor; delivery: Delivery },
	): Promise<unknown>;
};
export type AgentActions = {
	launch(
		api: ToolExecutionApi,
		ctx: Context,
		args: {
			name: string;
			task: string;
			handoff?: Static<typeof Handoff>;
			context?: "fresh" | "fork";
			location?: Static<typeof PlaceInput>;
			model?: Static<typeof ModelChoice>;
		},
		hooks: {
			delivery: Delivery;
			/** A session-local source, resolved by the extension. Never supplied by a tool as an arbitrary ID. */
			forkFrom?: ConversationKey;
			register(tx: Tx, key: ConversationKey): Promise<void>;
			rollback(tx: Tx, key: ConversationKey): Promise<void>;
		},
	): Promise<void>;
	update(
		api: ToolExecutionApi,
		ctx: Context,
		args: { name: string; model: Static<typeof ModelChoice> },
	): Promise<void>;
};
export type AgentExtension = {
	key: string;
	tools(runtime: AgentRuntime, actions: AgentActions): readonly CodeModeTool[];
	legacy?(input: unknown): JsonValue | undefined;
	accepts(tx: Tx, to: ConversationId, token: JsonValue): Promise<boolean>;
	complete(
		tx: Tx,
		to: ConversationId,
		token: JsonValue,
		back: ConversationId,
		outcome: Outcome,
		now: number,
	): Promise<
		| false
		| {
				drawn?: DrawnEntry;
				/** In the same durable transaction, after the report has read its submission tables. Only enqueue writes here. */
				afterAdmit?: () => Promise<void>;
		  }
	>;
};
export type AgentRoutes = ReadonlyMap<string, TableItem<AgentExtension>>;
export const AgentExtensions = subagentsPlugin.registry<readonly AgentExtension[], AgentRoutes>("extensions", {
	version: 1,
});
export const SubagentRuntime = subagentsPlugin.registry<AgentRuntime, AgentRuntime | undefined>("runtime", {
	version: 1,
});
