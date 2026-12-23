// Review only choices the current person can make. The store checks the final typed answer again.
import { type Context, withAbortSignal } from "@earendil-works/chord/context";
import {
	type Host,
	type JsonValue,
	NAME_MAX,
	NO_TIME,
	PI_WORKSPACE,
	type PiRoamPrincipal,
	type RequestView,
	type RolePlaceRow,
	RolePlaces,
	ThingKindsView,
	until,
	Workspace,
	withTicks,
} from "@earendil-works/pi-roam/v1";
import type { AttemptId } from "@earendil-works/pi-roam/v1/auth";

import { BoardKind } from "../plugins/canvas/contract.ts";
import { WidgetKind } from "../plugins/html-widgets/contract.ts";
import { DocumentKind } from "../plugins/markdown-documents/contract.ts";
import { type McpServerId, McpServerKind } from "../plugins/mcp/contract.ts";
import { McpSignInRequest } from "../plugins/mcp/sign-in-request.ts";
import { InstructionsKind } from "../plugins/prompt/contract.ts";
import { AskElevation, ThingRequestForm } from "../src/things/request-builtins.ts";
import { compatibleAddress, type desktopLogin, providerKind } from "./desktop-login.ts";

type Login = Awaited<ReturnType<typeof desktopLogin>>;
type FormOption = {
	id: string;
	name: string;
	field: string;
	value?: string;
	provider?: string;
	method?: string;
	apis?: string[];
};
export type FormInput = { choice: string; name?: string; value?: string; minutes?: number; api?: string };
const times = [15, 60, 240, 1440, 10080, 0];
export function grantOptions(rows: readonly RolePlaceRow[], row: RequestView) {
	const asked = rows.find((r) => r.workspace === row.workspace);
	const path = rows.find((r) => r.workspace === row.conversation?.session)?.path ?? asked?.path;
	const start = path?.findIndex((p) => p.workspace === row.workspace) ?? -1;
	if (!path || start < 0) return [];
	return path.slice(start).flatMap((p) => {
		const r = rows.find((r) => r.workspace === p.workspace && r.role === "admin");
		return r ? [{ id: r.workspace, name: r.name || "本机", field: "grant" }] : [];
	});
}
export function grantAnswer(place: string, minutes: number) {
	if (!times.includes(minutes)) throw new Error("duration");
	return { workspace: place, until: minutes === 0 ? NO_TIME : Date.now() + minutes * 60000 };
}
const forms = [
	{ kind: BoardKind.name, name: "画板", field: "name" },
	{ kind: DocumentKind.name, name: "文档", field: "markdown" },
	{ kind: InstructionsKind.name, name: "指令", field: "text" },
	{ kind: WidgetKind.name, name: "网页组件", field: "html" },
	{ kind: McpServerKind.name, name: "MCP 服务器", field: "url" },
];
export function makeInput(field: string, value: string): JsonValue {
	switch (field) {
		case "name":
			return {};
		case "text":
			return { text: value };
		case "html":
			return { html: value };
		case "markdown":
			return { markdown: value };
		case "url": {
			const url = new URL(value);
			if (!["http:", "https:"].includes(url.protocol) || url.username || url.password) throw new Error("address");
			return { transport: { kind: "http", url: url.href } };
		}
		default:
			throw new Error("field");
	}
}
export function requestForms(client: Host<PiRoamPrincipal>, ctx: Context, login: Login) {
	async function options(row: RequestView): Promise<FormOption[]> {
		return client.root(async (scope) => {
			if (row.type === AskElevation.name) {
				const places = await scope.get(RolePlaces, {
					under: PI_WORKSPACE,
					kind: "",
					containers: false,
					makes: "",
					activity: false,
				});
				return grantOptions((await until(places.list, () => true, scope)).rows, row);
			}
			if (row.type === McpSignInRequest.name) {
				const { server, workspace } = row.input as { server: McpServerId; workspace: RequestView["workspace"] };
				const resource = await scope.get(McpServerKind.contract, { workspace, thing: server });
				const edit = withTicks(resource, "edit");
				if (!edit) return [];
				const transport = await until(edit.transport, () => true, scope);
				if (transport?.kind !== "http" || (await until(edit.source, () => true, scope)) !== null) return [];
				const status = await until(
					edit.status,
					(s) => s.kind !== "connecting",
					withAbortSignal(AbortSignal.timeout(6000), scope),
				);
				if (status.kind !== "connected" && status.kind !== "signIn") return [];
				return [
					{
						id: transport.url,
						name: new URL(transport.url).host,
						field: status.kind === "connected" ? "connected" : "mcp",
					},
				];
			}
			if (row.type !== ThingRequestForm.name) return [];
			const input = row.input as { kind: string; category: string; prefill?: { input?: Record<string, unknown> } };
			const place = await scope.get(Workspace, { workspace: row.workspace });
			const present = withTicks(place, "present");
			if (!present) return [];
			const makes = await until(present.makes, () => true, scope);
			const view = await scope.get(ThingKindsView, {});
			const kinds = await until(view.kinds, () => true, scope);
			const offered = (kind: (typeof makes)[number]) =>
				makes.includes(kind) && (input.category === "kind" ? kind : kinds[kind]?.implements) === input.kind;
			const choices: FormOption[] = [];
			for (const f of forms) {
				if (!offered(f.kind)) continue;
				const pre = input.prefill?.input;
				const value = f.field === "url" ? (pre?.transport as { url?: string })?.url : pre?.[f.field];
				choices.push({ id: f.kind, name: f.name, field: f.field, value: typeof value === "string" ? value : "" });
			}
			for (const p of await login.providers()) {
				const kind = providerKind(p.id);
				if (kind && offered(kind.name))
					choices.push({
						id: JSON.stringify([p.id, p.method]),
						name: p.name,
						field: p.apis.length ? "compatible" : "login",
						apis: p.apis,
						provider: p.id,
						method: p.method,
					});
			}
			return choices;
		}, ctx);
	}
	async function mcp(row: RequestView, url: string, attempt?: AttemptId) {
		const { server, workspace } = row.input as { server: McpServerId; workspace: RequestView["workspace"] };
		return client.root(
			async (scope) => {
				const held = await scope.get(McpServerKind.contract, { workspace, thing: server });
				const edit = withTicks(held, "edit");
				if (!edit) throw new Error("edit");
				const transport = await until(edit.transport, () => true, scope);
				if (
					transport?.kind !== "http" ||
					transport.url !== url ||
					(await until(edit.source, () => true, scope)) !== null
				)
					throw new Error("changed");
				const status = await until(
					edit.status,
					(s) => s.kind !== "connecting",
					withAbortSignal(AbortSignal.timeout(6000), scope),
				);
				if (status.kind !== "signIn") throw new Error("challenge");
				if (!attempt) return edit.startSignIn({ method: "oauth" }, scope);
				await edit.signIn({ attempt }, scope);
				await until(edit.status, (s) => s.kind === "connected", scope);
				const remote = await until(edit.transport, () => true, scope);
				if (remote?.kind !== "http" || remote.url !== url || (await until(edit.source, () => true, scope)) !== null)
					throw new Error("changed");
			},
			withAbortSignal(AbortSignal.timeout(20000), ctx),
		);
	}
	async function complete(
		row: RequestView,
		form: FormInput,
		finish: (id: AttemptId) => Promise<void>,
		attempt?: AttemptId,
	): Promise<JsonValue | undefined> {
		const option = (await options(row)).find((o) => o.id === form.choice);
		if (!option) throw new Error("choice");
		if (row.type === AskElevation.name) return grantAnswer(option.id, form.minutes ?? -1);
		if (row.type === McpSignInRequest.name) {
			if (option.field === "connected") return {};
			if (attempt) {
				await mcp(row, option.id, attempt);
				return {};
			}
			await login.start({
				name: option.name,
				method: "oauth",
				request: row.request,
				start: async () => {
					const id = await mcp(row, option.id);
					if (!id) throw new Error("missing");
					return id;
				},
				save: finish,
			});
			return;
		}
		const name = form.name?.trim();
		if (!name || name.length > NAME_MAX) throw new Error("name");
		if ((option.field === "login" || option.field === "compatible") && option.provider && option.method) {
			const kind = providerKind(option.provider);
			if (!kind) throw new Error("provider");
			const connection = option.field === "compatible" ? compatibleAddress(form) : undefined;
			if (attempt) return { kind: kind.name, name, input: { attempt, ...(connection ? { connection } : {}) } };
			await login.start({
				name: connection ? new URL(connection.baseUrl).host : option.name,
				method: option.method,
				request: row.request,
				provider: option.provider,
				save: finish,
			});
			return;
		}
		return { kind: option.id, name, input: makeInput(option.field, form.value ?? "") };
	}
	return { options, complete };
}
