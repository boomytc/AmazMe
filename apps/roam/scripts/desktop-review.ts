// Query the service for revisions and patch paths instead of interpreting untrusted repository paths as commands.
import type { Context } from "@earendil-works/chord/context";
import type { Host, PiRoamPrincipal, SessionId } from "@earendil-works/pi-roam/v1";
import type { Location } from "@earendil-works/pi-roam/v1/harness";
import { Vcs } from "@earendil-works/pi-roam/v1/vcs";
export async function review(
	client: Host<PiRoamPrincipal>,
	ctx: Context,
	session: SessionId,
	at: Location | null,
	cmd: { op: string; path?: string; text?: string; folder?: string },
	emit: (event: Record<string, unknown>) => void,
) {
	if (!at) throw new Error("missing folder");
	await client.root(async (scope) => {
		const vcs = await scope.get(Vcs, { session });
		const repo = await vcs.stack({ at }, scope);
		const revisions = repo.kind === "repository" ? repo.stack.revisions : [];
		const revision = cmd.text ? revisions.find((r) => r.revision === cmd.text) : revisions[0];
		if (cmd.text && !revision) throw new Error("stale revision");
		const range = revision ? { from: revision.revision, to: revision.revision } : undefined;
		const result = range ? await vcs.files({ at, range, folder: cmd.folder }, scope) : undefined;
		if (cmd.op === "patch") {
			const item = result?.files.find((f) => f.path === cmd.path);
			if (!item || !range) throw new Error("stale file");
			const patch = await vcs.patch({ at, range, path: item.path, previous: item.previous }, scope);
			emit({ event: "patch", path: item.path, text: item.binary ? "二进制文件" : patch.text, cut: patch.cut });
		} else {
			emit({
				event: "changes",
				branch: repo.kind === "repository" ? repo.stack.branch : "",
				revisions: revisions.map((r) => ({
					id: r.revision,
					name: r.kind === "working" ? "未提交的更改" : r.title || r.short,
				})),
				revision: revision?.revision ?? "",
				files: result?.files ?? [],
				folders: result?.folders.map((f) => f.path) ?? [],
				folder: cmd.folder ?? "",
				cut: result?.cut ?? false,
			});
		}
	}, ctx);
}
