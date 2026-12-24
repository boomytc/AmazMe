// Connect the coordinator and monitor to the session’s agent runtime.

import { contribute, defineFacet, reportError, untilAborted } from "@earendil-works/pi-roam/v1";
import { conversationKey } from "@earendil-works/pi-roam/v1/harness";
import { type OpenHarness, RunDependencies, SessionHarness } from "@earendil-works/pi-roam/v1/worker/harness";
import { SkillPrompts } from "@earendil-works/pi-roam/v1/worker/prompt";
import { AgentExtensions, SubagentRuntime } from "@earendil-works/pi-roam/v1/worker/subagents";
import { swarmInstructions } from "./instructions.ts";
import { swarmPlugin } from "./plugin.ts";
import { monitorAt } from "./stalls.ts";
import { type Board, type Post, SwarmResult } from "./swarm.ts";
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
					const latest = new Map<string, Post>();
					for (const p of b.posts) if (p.kind === "result") latest.set(p.agent, p);
					const reports = b.members.flatMap((m) => {
						const post = latest.get(m.name);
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
		let started = () => {};
		part.contribute(AgentExtensions, [
			{
				key: swarmPlugin.name,
				tools: (team, actions) => swarmTools(team, actions, () => started()),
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

		const harness = part.registry(SessionHarness);
		part.onLive(async (ctx) => {
			const watch = await harness.watch(ctx);
			let timer: ReturnType<typeof setTimeout> | undefined;
			let busy = false;
			let checked = -1;
			let deadline: number | undefined;
			let generation = 0;
			let detach: (() => void) | undefined;
			function schedule() {
				clearTimeout(timer);
				if (busy || ctx.abortSignal?.aborted || deadline === undefined) return;
				const at = deadline;
				// Busy members can outlast their deadline without changing the board.
				const wait = Math.max(at - Date.now(), checked === at ? 30000 : 0);
				timer = setTimeout(
					async () => {
						busy = true;
						checked = at;
						try {
							if (runtime.value) await monitor(runtime.value, ctx);
						} catch (error) {
							if (!ctx.abortSignal?.aborted && !harness.value?.closing) reportError("Swarm monitor", error, ctx);
						} finally {
							busy = false;
							schedule();
						}
					},
					Math.min(wait, 2147483647),
				);
			}
			async function attach(open: OpenHarness | undefined) {
				const id = ++generation;
				detach?.();
				detach = undefined;
				deadline = undefined;
				checked = -1;
				clearTimeout(timer);
				if (!open || open.closing) return;
				let changed = false;
				function update(board?: Board) {
					changed = true;
					if (id !== generation) return;
					deadline = monitorAt(board);
					schedule();
				}
				try {
					const handle = await open.durable.observeDoc(
						SwarmDoc,
						{
							advance: (call) => update(call.kind === "value" ? call.value.current : undefined),
							end: () => update(),
						},
						ctx,
					);
					if (!handle) return;
					if (id !== generation || ctx.abortSignal?.aborted) {
						handle.detach();
						return;
					}
					detach = () => handle.detach();
					if (!changed) update(handle.value.current);
				} catch (error) {
					if (!open.closing && !ctx.abortSignal?.aborted) reportError("Swarm observation", error, ctx);
				}
			}
			// No document is created until the first board. Reattach after its commit or a harness reload.
			started = () => {
				if (!detach) void attach(harness.value);
			};
			try {
				watch.start(async () => attach(harness.value));
				await attach(harness.value);
				await untilAborted(ctx);
			} finally {
				started = () => {};
				generation++;
				detach?.();
				clearTimeout(timer);
				await watch.stop();
			}
		});
	});
});
