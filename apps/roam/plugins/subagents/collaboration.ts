// Describe the available interface once. Ordinary tool activity never triggers delegation prompts.
import { CODEMODE_TOOL_NAME, section } from "@earendil-works/pi-roam/v1/worker";
import { Brief } from "./handoff.ts";
import { subagentTool } from "./names.ts";

const spawn = subagentTool("spawn");

export const collaboration = section("collaboration", async ({ agent, read, conversationId }, ctx) => {
	if (!agent.tools.some((t) => t.name === CODEMODE_TOOL_NAME) || !agent.callable.some((t) => t.name === spawn))
		return undefined;
	const assignment = await read.snapshot(Brief, conversationId, ctx);
	return [
		...(assignment?.purpose ? [`Assignment purpose: ${assignment.purpose}.`] : []),
		`Optional delegation: ${spawn}({name, task}) directly or via codemode. Coordinate shared writes.`,
		"Reports reach only the caller automatically. Collect dependencies and verify results before replying. Use wait:true to block.",
	].join("\n");
});
