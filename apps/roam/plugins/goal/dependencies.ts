// Join a requested team by its public command and run number, alongside caller-bound agent deliveries.
import type { ConversationId, Tx } from "@earendil-works/pi-roam/v1/worker";
import type { RunDependency, RunStatus } from "@earendil-works/pi-roam/v1/worker/harness";
import { type Goal, TEAM_COMMAND } from "./contract.ts";

// Reserve the public command even with the provider disabled. A mention in prose never requests a team.
export function teamCommand(g: Goal) {
	return !g.guided && g.objective.split(/\s/, 1)[0] === `/${TEAM_COMMAND}` ? TEAM_COMMAND : undefined;
}
export function teamSource(sources: RunDependency[]) {
	const teams = sources.filter((source) => source.team?.command === TEAM_COMMAND);
	return teams.length === 1 ? teams[0] : undefined;
}
type Dependencies =
	| { state: "ready"; reports?: RunStatus["reports"] }
	| { state: "waiting" }
	| { state: "paused" | "missing"; reason: string };

/** Resolve the provider only when the registry changes. Keep live status reads inside the caller's transaction. */
export function links(sources: RunDependency[]) {
	const provider = teamSource(sources);
	const deliveries = sources.filter((source) => !source.team);
	return {
		team: provider?.team,
		delegates: (name: string, args: Readonly<Record<string, unknown>>) =>
			sources.some((source) => source.delegates?.(name, args)),
		async status(tx: Tx, id: ConversationId, g: Goal): Promise<Dependencies> {
			const required = teamCommand(g);
			if ((required || g.team) && !provider)
				return {
					state: "paused",
					reason: "The requested team plugin is unavailable or ambiguous. Enable a single provider and resume.",
				};
			for (const source of deliveries) {
				if ((await source.read(tx, id))?.state === "working") return { state: "waiting" };
			}
			if (!g.team)
				return required
					? { state: "missing", reason: "Start the requested Swarm and obtain a member report before submitting." }
					: { state: "ready" };
			const team = await provider?.read(tx, id, g.team);
			if (team?.state === "working") return { state: "waiting" };
			if (!team || team.run !== g.team)
				return { state: "paused", reason: "Check the linked Swarm before completing." };
			if (team.state === "paused") return { state: "paused", reason: "Swarm paused. Resume or finish the board." };
			if (team.state !== "finished")
				return { state: "missing", reason: "Read the Swarm reports, integrate the work and finish the board." };
			if (required && !team.reports?.length)
				return { state: "paused", reason: "The requested Swarm produced no completed member reports." };
			return { state: "ready", reports: team.reports };
		},
	};
}
