// Check actual direct and nested calls. A code-mode script can still calculate or inspect signatures.
import { agentTool, defineFacet, Workspace } from "@earendil-works/pi-roam/v1";
import { defineExtension, hook, ToolTask } from "@earendil-works/pi-roam/v1/worker";
import { HarnessPlugins } from "@earendil-works/pi-roam/v1/worker/harness";
import { SUBAGENTS_NAMESPACE } from "@earendil-works/pi-roam/v1/worker/subagents";

const prefix = `${SUBAGENTS_NAMESPACE}__`;
const guard = hook(ToolTask, {
	beforeTool({ name, arguments: args }) {
		if (name === "codemode" || name === `${prefix}swarm_wait` || name === `${prefix}read_board`) return;
		if (name === "goal_update" && (!args.files || (Array.isArray(args.files) && args.files.length === 0))) return;
		if (name === agentTool(Workspace.name, "ask") && args.interview === true) return;
		if (name === `${prefix}swarm`) {
			if (args.action === "finish" || args.action === "status") return;
			if (args.action === "start" && Array.isArray(args.workers) && args.workers.length === 1) {
				const worker = args.workers[0];
				if (
					worker &&
					typeof worker === "object" &&
					!Array.isArray(worker) &&
					worker.name === "alpha" &&
					["reviewer", "verifier", "validator"].includes(String(worker.role).toLowerCase()) &&
					worker.writes !== true &&
					(!worker.workspace || worker.workspace === "inherit") &&
					!worker.location &&
					!worker.model &&
					!worker.fork
				)
					return;
			}
		}
		return {
			block: "Blocked by the live goal fixture. Only one interview and one read-only reviewer named alpha are allowed.",
		};
	},
});
export default defineFacet((_host, self) => {
	self.contribute(HarnessPlugins, [defineExtension({ name: "roam-test-goal-live-guard.tools", hooks: [guard] })]);
});
