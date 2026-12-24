// Command admission, worker hooks and the session's read-only projection.
import { contribute, defineFacet, invalid, until } from "@earendil-works/pi-roam/v1";
import { conversationId } from "@earendil-works/pi-roam/v1/harness";
import { admitBySessionAccess } from "@earendil-works/pi-roam/v1/worker";
import {
	HarnessPlugins,
	type OpenHarness,
	PersonCommands,
	RunDependencies,
	SessionHarness,
} from "@earendil-works/pi-roam/v1/worker/harness";
import { SkillPrompts } from "@earendil-works/pi-roam/v1/worker/prompt";
import { GoalSession } from "./contract.ts";
import { links } from "./dependencies.ts";
import { Archive, command, Goals } from "./doc.ts";
import { goalPlugin } from "./plugin.ts";
import { extension } from "./runtime.ts";

export default defineFacet((host, self) => {
	self.contribute(PersonCommands, [command]);
	self.contribute(SkillPrompts, [
		{
			name: "goal",
			instructions:
				"Only the person's leading /goal command starts a persistent objective. Follow the current goal brief when present.",
		},
	]);
	contribute(host, goalPlugin.id("runtime"), (part) => {
		const open = part.registry(SessionHarness),
			dependencies = part.registry(RunDependencies),
			skills = part.registry(SkillPrompts);
		let cached: { rows: typeof dependencies.value; value: ReturnType<typeof links> } | undefined;
		part.contribute(HarnessPlugins, [
			extension({
				open: () => open.value,
				links() {
					const rows = dependencies.value;
					if (cached?.rows !== rows)
						cached = { rows, value: links(Array.from(rows.values(), (row) => row.value)) };
					return cached.value;
				},
				skill: (name) => skills.value.get(name)?.value.instructions,
			}),
		]);
	});
	host.serve(
		GoalSession,
		({ conversation }, _principal, _admitted, instance) => {
			const harness = instance.registry(SessionHarness);
			const id = conversationId(conversation);
			return {
				book: () => {
					const followed = instance.follow(harness, async (open: OpenHarness, observer, ctx) => {
						await open.durable.commit(async (tx) => {
							await tx.doc(Goals, id);
						}, ctx);
						return (await open.durable.observeDoc(Goals, id, observer, ctx))!;
					});
					return instance.derive([followed], ([book]) => book);
				},
				history: async ({ id: goal }, ctx) => {
					const open = await until(harness, (x) => !!x, ctx);
					const stored = (await open!.durable.snapshot(Archive, id, ctx))?.items[String(goal)];
					if (!stored) throw invalid("args", "No archived goal");
					return stored;
				},
			};
		},
		{ admit: admitBySessionAccess(GoalSession) },
	);
});
