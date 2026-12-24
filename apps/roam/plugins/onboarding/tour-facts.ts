// What the tour reads of the reader's real Pi (`useTourFacts`, spec §3.4): whether a provider is connected, whether
// Global's Session defaults name a model a connected provider offers, whether the tour's session is live, whether its
// agent lives in it and whether it was asked anything yet. Read, never stored: each fact is the page's live answer,
// `undefined` while it is read. The step table (`steps.ts`) turns them into states.

import { idOf, NO_KIND, type ThingListRow, ThingsList, type WorkspaceId } from "@earendil-works/pi-roam/v1";
import type { ModelChoice } from "@earendil-works/pi-roam/v1/harness";
import type { ProviderRows } from "@earendil-works/pi-roam/v1/providers";
import { AgentKind } from "@earendil-works/pi-roam/v1/sessions";
import { useHeld, useWorkspace } from "@earendil-works/pi-roam/v1/web";
import { useSessionModels } from "@earendil-works/pi-roam/v1/web/providers";
import { useNearestDefaults } from "@earendil-works/pi-roam/v1/web/sessions";
import { useMemo } from "react";
import { useGlobalStage } from "./global-stage.tsx";
import type { FactValues } from "./steps.ts";

/** The tour's session as the page has it: none made, being read, live with its name, or gone. */
export type SessionFact =
	| { readonly kind: "none" }
	| { readonly kind: "loading" }
	| {
			readonly kind: "live";
			readonly session: WorkspaceId;
			readonly name: string;
			/** Where it sits: Pi, its project, or wherever a move by hand put it. */
			readonly parent: WorkspaceId;
	  }
	| { readonly kind: "gone" };

/**
 * Everything the tour reads (see the file's head): the step table's facts, with the session and whether its agent was
 * asked anything yet.
 */
export type TourFacts = FactValues & {
	readonly sessionFact: SessionFact;
	/** Whether the session's agent was asked anything: a run going or ended, or an answer (its row's summary says). */
	readonly asked: boolean;
};

/** What the facts read of the session: its info, and its row's facts (whether its agent was asked). */
const SESSION_READ = ["info", "activity"] as const;

/** A things list, read by the hold so its first answer carries it. */
const LIST = ["list"] as const;

/** Only offer chat models from the providers visible in this tour. */
export function useTourModels(pi: WorkspaceId) {
	const { global } = useGlobalStage();
	const offered = useSessionModels(pi, "new");
	return useMemo(() => {
		if (global.kind === "loading") return { kind: "loading" } as const;
		if (offered.kind !== "ready") return offered;
		const rows =
			global.kind === "ready"
				? offered.rows.filter(
						(row) =>
							row.models.length > 0 && global.providers.some((provider) => provider.thing === row.provider),
					)
				: [];
		return { kind: "ready", rows } as const;
	}, [global, offered]);
}

/** A saved default can outlive its provider or disappear from the provider's catalog. */
export function availableDefault(rows: readonly ProviderRows[], choice: ModelChoice | null) {
	return choice !== null &&
		rows.some((row) => row.provider === choice.provider && row.models.some((info) => info.model === choice.model))
		? choice
		: null;
}

/**
 * The facts at Pi `pi` (its id, as `info` gave it) for the tour's session `session` (`null`: none made). The session's
 * list is held only once it is live.
 */
export function useTourFacts(pi: WorkspaceId, session: WorkspaceId | null): TourFacts {
	const { global } = useGlobalStage();
	const provider = global.kind === "loading" ? undefined : global.kind === "ready" && global.providers.length > 0;
	const offered = useTourModels(pi);
	const nearest = useNearestDefaults(pi);
	const defaultsModel =
		nearest.kind === "loading" || offered.kind === "loading"
			? undefined
			: nearest.kind === "ready" &&
				offered.kind === "ready" &&
				availableDefault(offered.rows, nearest.defaults?.model ?? null) !== null;
	const sessionHold = useWorkspace(session ?? undefined, SESSION_READ);
	const sessionFact = useMemo((): SessionFact => {
		if (session === null) return NO_SESSION;
		switch (sessionHold.kind) {
			case "loading":
				return LOADING_SESSION;
			// Archived, removed or out of reach: the tour makes a new one on the person's press.
			case "unavailable":
			case "failed":
				return GONE;
			case "ready": {
				const { info } = sessionHold.held.data;
				// A present session has a parent: only Pi has none.
				return info.present && info.parent !== null
					? { kind: "live", session, name: info.name, parent: info.parent }
					: GONE;
			}
		}
	}, [session, sessionHold]);
	const live = sessionFact.kind === "live" ? sessionFact.session : undefined;
	// The sessions plugin's summary (`SessionSummary`): `idle` with no answer until the first ask.
	const summary = sessionHold.kind === "ready" ? sessionHold.held.data.activity.summary : null;
	const asked = summary !== null && (summary.run !== "idle" || summary.answeredAt !== 0);
	const sessionThings = useList(live);
	return useMemo((): TourFacts => {
		const atSession = sessionRead(sessionFact, sessionThings);
		return {
			provider,
			defaultsModel,
			session: sessionFact.kind === "loading" ? undefined : sessionFact.kind === "live",
			agent: atSession((rows) => rows.some((row) => row.from === null && idOf(AgentKind, row) !== undefined)),
			sessionFact,
			asked,
		};
	}, [provider, defaultsModel, sessionFact, sessionThings, asked]);
}

const NO_SESSION: SessionFact = { kind: "none" };
const LOADING_SESSION: SessionFact = { kind: "loading" };
const GONE: SessionFact = { kind: "gone" };

/** A things list's rows as the facts take them: read, not readable (no rows), or still loading. */
type Rows = readonly ThingListRow[] | "unreadable" | undefined;

/** Every thing living in or coming down to `workspace` (none given: nothing held, `undefined`). */
function useList(workspace: WorkspaceId | undefined): Rows {
	const hold = useHeld(ThingsList, workspace === undefined ? undefined : { workspace, kind: NO_KIND, from: "" }, LIST);
	switch (hold.kind) {
		case "loading":
			return undefined;
		case "unavailable":
		case "failed":
			return "unreadable";
		case "ready":
			return hold.held.data.list.rows;
	}
}

/** A fact read off a list: `undefined` while it loads, `false` where it can't be read. */
type ListFact = (test: (rows: readonly ThingListRow[]) => boolean) => boolean | undefined;

/** The session's facts by its list: none while there is no live session, loading while either is read. */
function sessionRead(fact: SessionFact, rows: Rows): ListFact {
	return (test) => {
		if (fact.kind === "loading") return undefined;
		if (fact.kind !== "live" || rows === "unreadable") return false;
		return rows === undefined ? undefined : test(rows);
	};
}
