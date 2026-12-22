// Server facet serving SiblingCopy to relay authorized conversation history between sibling sessions.

import { allow, constant, defineFacet, deny, forbidden, invalid, Workspace } from "@earendil-works/pi-roam/v1";
import { callerKey, ServerRuntime, SessionAccess } from "@earendil-works/pi-roam/v1/server";
import { RewindSession, SiblingCopy } from "./contract.ts";

// Workers cannot access another session's objects. Only relay an authorised person's
// history between siblings. Neither the page nor the caller can provide raw entries.
export default defineFacet((host) => {
	host.serve(
		SiblingCopy,
		({ source, target }, _principal, _admission, self) => {
			const runtime = self.registry(ServerRuntime);
			return {
				copy: async ({ conversation, at }, ctx) => {
					const a = (await ctx.get(Workspace, { workspace: source })).info.value;
					const b = (await ctx.get(Workspace, { workspace: target })).info.value;
					if (!a.present || !b.present || !b.private || a.parent !== b.parent)
						throw forbidden("只能复制到同一位置的私有会话");
					return runtime.value.host.root(async (server) => {
						const src = await server.get(RewindSession, { session: source });
						const dst = await server.get(RewindSession, { session: target });
						const chunks: string[] = [];
						let from = 1;
						while (from <= at) {
							const { rows } = await src.historyPage!({ conversation, at, from }, server);
							const last = JSON.parse(rows).at(-1)?.id;
							if (!Number.isSafeInteger(last) || last < from || last > at)
								throw invalid("args", "历史记录不完整");
							chunks.push(rows);
							from = last + 1;
						}
						return dst.importHistory!({ chunks }, server);
					}, ctx);
				},
			};
		},
		{
			admit: ({ source, target }, principal, self) => {
				const no = deny("无法复制会话历史");
				if (principal.kind !== "person" || source === target) return constant(no);
				const key = callerKey(principal);
				const access = (session: typeof source) => self.get(SessionAccess, { session, callerKey: key }).answer;
				return self.derive([access(source), access(target)], ([a, b]) =>
					a?.ticks.includes("configure") && b?.ticks.includes("configure") && b.ticks.includes("send")
						? allow({})
						: no,
				);
			},
		},
	);
});
