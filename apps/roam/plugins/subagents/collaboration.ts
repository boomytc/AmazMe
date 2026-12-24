// Describe the available interface once. Ordinary tool activity never triggers delegation prompts.
import { CODEMODE_TOOL_NAME, section } from "@earendil-works/pi-roam/v1/worker";
import { Brief } from "./handoff.ts";
import { subagentTool } from "./names.ts";
import { spawnExample } from "./tool.ts";

const spawn = subagentTool("spawn");

export const collaboration = section("collaboration", async ({ agent, read, conversationId }, ctx) => {
	if (!agent.tools.some((t) => t.name === CODEMODE_TOOL_NAME) || !agent.callable.some((t) => t.name === spawn))
		return undefined;
	const assignment = await read.snapshot(Brief, conversationId, ctx);
	return [
		...(assignment?.purpose
			? [
					`Assignment purpose: ${assignment.purpose}. If you depend on a child, collect its result before your final reply to the caller. Later reports return to you alone.`,
				]
			: []),
		`Delegation is optional at every level. ${spawn} is available directly and in codemode. Required fields are name and task. Example with optional handoff:\n${spawnExample}`,
		"Fresh context includes the assignment. Shared fields handoff.objective and handoff.constraints carry forward. A fork also sees completed turns.",
		"Independent assignments can run together. Coordinate shared writes. Without wait, continue your own work. Reports arrive automatically, even after the turn ends. No polling or follow-up message is needed. Use wait:true for an inline answer.",
		"If you delegate, collect the results you rely on and verify the integrated outcome before claiming completion.",
	].join("\n");
});
