// A model can supply a plan, evidence and a completion candidate. Only the reviewer can close a goal.
import { arr, int, invalid, obj, oneOf, opt, str } from "@earendil-works/pi-roam/v1";
import { defineTool } from "@earendil-works/pi-roam/v1/worker/harness";
import { type FileVersion, missingInterview, PlanItem, pending, running, valid } from "./contract.ts";
import { directions, Goals } from "./doc.ts";
import { fingerprint } from "./evidence.ts";
import { TOOL } from "./plugin.ts";
import { gap, sourcesFor, transition, usable } from "./state.ts";
export const update = defineTool({
	name: TOOL,
	scope: "main",
	direct: true,
	requiresSection: "goal",
	callers: ["model"],
	replay: "safe",
	executionMode: "sequential",
	description:
		"Only for an active /goal. plan once with tasks [{title,check,proof,parent?}] (1-based). Set proof to result for executed checks, file for file deliverables, answer for prose. record a task number with summary, successful receipt IDs in sources and optional relative files. status lists checks and up to 12 recent eligible receipt IDs. submit after all checks. block with summary only for a real external blocker. wait only for a pending user answer or delegated work.",
	parameters: obj({
		action: oneOf("plan", "record", "submit", "block", "wait", "status"),
		tasks: opt(arr(PlanItem)),
		task: opt(int({ min: 1 })),
		summary: opt(str({ max: 1000 })),
		sources: opt(arr(int({ min: 1 }))),
		files: opt(arr(str({ min: 1, max: 1024 }))),
	}),
	async execute(args, api, ctx) {
		const id = api.conversationId;
		const before = (await api.snapshot(Goals, id, ctx))?.current;
		if (!before || !running(before)) throw invalid("args", "No active goal");
		const { action, tasks, task, sources = [], files = [] } = args;
		const summary = args.summary?.trim();
		if (files.length > 8 || sources.length > 12) throw invalid("args", "Use up to 8 files and 12 receipts per step");
		const versions: FileVersion[] = [];
		if (action === "record") for (const path of new Set(files)) versions.push(await fingerprint(api.env, path, ctx));
		const text = await api.commit(async (tx) => {
			const g = (await tx.doc(Goals, id)).current;
			if (!g || g.id !== before.id || g.revision !== before.revision || !running(g))
				throw invalid("args", "Goal changed");
			const now = api.now();
			await directions(tx, id, g, now);
			if (g.hold && action !== "status") throw invalid("args", "Wait for the pending decision");
			if (g.guided && !g.clarified && !g.question && action !== "status" && action !== "block")
				throw invalid("args", missingInterview);
			if (g.question && action !== "status" && action !== "wait" && action !== "block")
				throw invalid("args", "Wait for the answer first");
			if (action !== "status" && g.lastCall !== api.taskId) {
				if (action === "plan") {
					if (g.tasks.length && !g.canReplan) throw invalid("args", "Plan already set. Use record.");
					if (
						!tasks?.length ||
						tasks.length > 48 ||
						tasks.some((t, i) => !t.title.trim() || !t.check.trim() || (t.parent ?? 0) > i)
					)
						throw invalid("args", "Plan needs 1–48 acceptance checks. A parent must precede its child.");
					delete g.canReplan;
					g.tasks = tasks;
					g.guided = false;
					g.current = 1;
					g.advanced = true;
					transition(g, "active", "Plan recorded", now);
				} else if (action === "record") {
					if (!summary || !task || !g.tasks[task - 1])
						throw invalid("args", "Specify a task number and concrete evidence");
					if (g.policy.ordered && pending(g) !== task)
						throw invalid("args", `Verify the next ordered step first: ${pending(g)}`);
					for (const seq of sources)
						if (!g.receipts.some((r) => r.id === seq && usable(g, r)))
							throw invalid(
								"args",
								`Invalid, failed or obsolete receipt #${seq}. Use goal_progress.sources IDs only. For proof=answer, summarize the confirmed choice without sources.`,
							);
					const row = g.tasks[task - 1]!;
					if (row.proof === "result" && !sources.length)
						throw invalid("args", "This check requires a successful tool receipt");
					if (row.proof === "file" && !versions.length)
						throw invalid("args", "This check requires a file version");
					delete g.canReplan;
					if (!valid(g, row)) g.advanced = true;
					row.evidence = {
						summary,
						sources: [...new Set(sources)],
						files: versions,
						revision: g.revision,
						at: now,
					};
					g.current = pending(g);
					g.submitted = false;
					transition(g, "active", `#${task} · ${summary}`, now);
				} else if (action === "submit") {
					if (g.guided || !g.tasks.length || pending(g)) throw invalid("args", gap(g) ?? "Finish planning");
					if (!g.submitted) g.advanced = true;
					g.submitted = true;
					transition(g, "active", "Ready for review", now);
				} else {
					if (!summary) throw invalid("args", "Give the specific blocker or dependency");
					g.hold = action === "block" ? "blocked" : "waiting";
					g.note = summary;
				}
				g.lastCall = api.taskId;
			}
			return JSON.stringify({
				phase: g.phase,
				next: g.current,
				revision: g.revision,
				...(action === "status" && {
					checks: g.tasks.map((s, i) => [i + 1, s.check, valid(g, s)]),
					sources: sourcesFor(g),
				}),
				instruction: g.submitted ? "Give the final answer now." : g.note,
			});
		}, ctx);
		return { output: [{ type: "text" as const, text }] };
	},
});
