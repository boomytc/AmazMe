// Worker facet serving Deliveries and Ledger durables and registering the agent artifact-delivery tool.

import {
	allow,
	bool,
	constant,
	contribute,
	defineFacet,
	deny,
	forbidden,
	invalid,
	obj,
	pathBelow,
	pathOf,
	pathParts,
	str,
	until,
} from "@earendil-works/pi-roam/v1";
import { conversationKey } from "@earendil-works/pi-roam/v1/harness";
import { admitBySessionAccess, defineDoc, defineExtension } from "@earendil-works/pi-roam/v1/worker";
import {
	answered,
	defineTool,
	HarnessPlugins,
	type OpenHarness,
	SessionHarness,
	SessionSettings,
} from "@earendil-works/pi-roam/v1/worker/harness";
import { artifactsPlugin } from "./plugin.ts";
import { Ledger } from "./private.ts";
import { Deliveries } from "./register.ts";

type Item = { machine: string; folder: string; path: string };
const same = (a: Item, b: Item) => a.machine === b.machine && a.folder === b.folder && a.path === b.path;

const Doc = defineDoc<{ items: (Item & { mark?: string })[] }>({
	scope: "session",
	kind: "pi.artifacts.deliveries",
	version: 1,
	initial: () => ({ items: [] }),
	checkpointWhen: () => true,
});

// This is a label, not evidence a file exists or a capability to access it.
// Files must independently authorize any subsequent user action, including symlink resolution.
export function validDelivery(folder: string, path: string): boolean {
	const folderParts = pathParts(folder);
	const fileParts = pathParts(path);
	if (!folderParts || !fileParts || folderParts.rules.system !== "posix" || fileParts.rules.system !== "posix")
		return false;
	// biome-ignore lint/suspicious/noControlCharactersInRegex: intentionally rejects control characters in delivery paths
	if (path.length > 4096 || /[\x00-\x1f\x7f-\x9f\\\u202a-\u202e\u2066-\u2069]/u.test(path)) return false;
	if (pathOf(fileParts) !== path) return false;
	const below = pathBelow(folder, path);
	return below !== undefined && below.length > 0;
}

export default defineFacet((host) => {
	contribute(host, artifactsPlugin.id("registration"), (self) => {
		const harness = self.registry(SessionHarness);
		const settings = self.registry(SessionSettings);
		const register = defineTool({
			name: "register_delivery",
			direct: true,
			scope: "main",
			replay: "safe",
			description:
				"Register a finished file you are explicitly delivering to the user in this session’s Artifacts. Give its absolute path under the current working folder. Metadata only; does not read, write, verify or grant file access. Visible to all session readers. Never register secrets, scratch scripts, dependencies or routine project edits.",
			structuredOutputSchema: obj({ registered: bool(), path: str() }),
			parameters: obj({ path: str({ min: 2, max: 4096 }) }),
			execute: async ({ path }, api, ctx) => {
				const open = harness.value;
				const key = conversationKey(api.conversationId);
				const active = () => {
					const s = settings.value;
					return open && open === harness.value && !open.closing && s?.known && !s.ended && s.main === key;
				};
				if (!open || !active()) throw forbidden("Only the current main conversation can register deliveries");
				const location = await open.location(key, ctx);
				if (!location || !validDelivery(location.folder, path))
					throw invalid("args", "Expected a clean absolute file path under the current session folder");
				const item = {
					machine: location.machine,
					folder: location.folder,
					path,
				};
				await api.commit(async (tx) => {
					const doc = await tx.doc(Doc);
					if (!active()) throw forbidden("The main conversation changed");
					if (doc.items.some((row) => same(row, item))) return;
					if (doc.items.length >= 256) throw invalid("args", "Session delivery limit reached (256)");
					doc.items.push(item);
				}, ctx);
				return answered({ registered: true, path });
			},
		});
		self.contribute(HarnessPlugins, [
			defineExtension({
				name: artifactsPlugin.id("deliver"),
				tools: [register],
			}),
		]);
	});
	host.serve(
		Ledger,
		(_params, _principal, _admitted, self) => {
			const harness = self.registry(SessionHarness);
			return {
				list: async (_, ctx) => {
					const open = await until(harness, (x) => !!x, ctx);
					return open!.durable.commit(
						async (tx) =>
							(await tx.doc(Doc)).items.map(({ machine, folder, path, mark }) => ({
								item: { machine, folder, path },
								mark: mark ?? "",
							})),
						ctx,
					);
				},
				change: async ({ item, expected, next }, ctx) => {
					const open = await until(harness, (x) => !!x, ctx);
					await open!.durable.commit(async (tx) => {
						const doc = await tx.doc(Doc);
						const idx = doc.items.findIndex((r) => same(r, item));
						const r = doc.items[idx];
						if (!r || (r.mark ?? "") !== expected) throw invalid("args", "交付记录已变化");
						if (next === "removed") doc.items.splice(idx, 1);
						else if (next) r.mark = next;
						else delete r.mark;
					}, ctx);
					return null;
				},
			};
		},
		{
			admit: (_, p) => constant(p.kind === "server" ? allow({}) : deny("仅限服务端")),
		},
	);
	host.serve(
		Deliveries,
		(_params, _principal, _admitted, self) => {
			const harness = self.registry(SessionHarness);
			return {
				items: () => {
					const followed = self.follow(harness, async (open: OpenHarness, observer, ctx) => {
						await open.durable.commit(async (tx) => {
							await tx.doc(Doc);
						}, ctx);
						return (await open.durable.observeDoc(Doc, observer, ctx))!;
					});
					return self.derive([followed], ([doc]) =>
						doc.items.map(({ machine, folder, path }) => ({
							machine,
							folder,
							path,
						})),
					);
				},
				forget: async (item, ctx) => {
					const open = await until(harness, (x) => x !== undefined, ctx);
					await open!.durable.commit(async (tx) => {
						const doc = await tx.doc(Doc);
						const i = doc.items.findIndex((row) => same(row, item));
						if (i >= 0) {
							if (doc.items[i]?.mark) throw invalid("args", "请先解除托管");
							doc.items.splice(i, 1);
						}
					}, ctx);
					return null;
				},
			};
		},
		{ admit: admitBySessionAccess(Deliveries) },
	);
});
