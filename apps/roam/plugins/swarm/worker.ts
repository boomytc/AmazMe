// Connect the coordinator and monitor to the session’s agent runtime.

import { contribute, defineFacet, sleep } from "@earendil-works/pi-roam/v1";
import { conversationKey } from "@earendil-works/pi-roam/v1/harness";
import { RunDependencies } from "@earendil-works/pi-roam/v1/worker/harness";
import { SkillPrompts } from "@earendil-works/pi-roam/v1/worker/prompt";
import { AgentExtensions, SubagentRuntime } from "@earendil-works/pi-roam/v1/worker/subagents";
import { swarmInstructions } from "./instructions.ts";
import { swarmPlugin } from "./plugin.ts";
import { SwarmResult } from "./swarm.ts";
import { currentMember, type Dispatch, recordResult, SwarmArchive, SwarmDoc } from "./swarm-doc.ts";
import { deliverResult, monitor, serveSwarm } from "./swarm-runtime.ts";
import { delegates, swarmTools, teamRun } from "./swarm-tools.ts";

function dispatch(value: unknown): value is Dispatch {
	return (
		!!value &&
		typeof value === "object" &&
		"id" in value &&
		Number.isSafeInteger(value.id) &&
		"generation" in value &&
		Number.isSafeInteger(value.generation)
	);
}
export default defineFacet((host, self) => {
	serveSwarm(host);
	self.contribute(RunDependencies, [
		{
			name: swarmPlugin.name,
			team: teamRun,
			delegates,
			async read(tx, id, run) {
				const current = (await tx.doc(SwarmDoc)).current;
				const b =
					run === undefined || current?.id === run
						? current
						: (await tx.doc(SwarmArchive)).runs.find((r) => r.id === run);
				if (!b || b.coordinator !== conversationKey(id)) return;
				if (b.phase === "finished") {
					const reports = b.members.flatMap((m) => {
						const post = b.posts.findLast((p) => p.kind === "result" && p.agent === m.name);
						return post?.state === "done" && m.state === "done"
							? [{ agent: m.name, seq: post.seq, text: post.text.slice(0, 1200) }]
							: [];
					});
					return { run: b.id, state: "finished", reports };
				}
				return {
					run: b.id,
					state:
						b.phase !== "live" ? "paused" : b.members.some((m) => m.state === "working") ? "working" : "ready",
				};
			},
		},
	]);
	self.contribute(SkillPrompts, [{ name: "swarm", instructions: swarmInstructions }]);
	contribute(host, swarmPlugin.id("monitor"), (part) => {
		const runtime = part.registry(SubagentRuntime);
		part.contribute(AgentExtensions, [
			{
				key: swarmPlugin.name,
				tools: swarmTools,
				legacy: (input) =>
					input && typeof input === "object" && "swarm" in input && dispatch(input.swarm)
						? input.swarm
						: undefined,
				async accepts(tx, to, token) {
					return dispatch(token) && !!currentMember((await tx.doc(SwarmDoc)).current, to, token);
				},
				async complete(tx, to, token, back, outcome, now) {
					if (!dispatch(token)) return false;
					const result = await recordResult(tx, to, token, back, outcome, now);
					if (!result) return false;
					const team = runtime.value;
					const { board, state } = result;
					return {
						...(state === "done" ? { drawn: { kind: SwarmResult, data: { id: token.id } } } : {}),
						...(team ? { afterAdmit: () => deliverResult(tx, team, board, now) } : {}),
					};
				},
			},
		]);

		part.onLive(async (ctx) => {
			while (!ctx.abortSignal?.aborted) {
				await sleep(30000, ctx);
				if (runtime.value) await monitor(runtime.value, ctx);
			}
		});
	});
});
