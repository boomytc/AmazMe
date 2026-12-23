// Keep the credential and its adoption on the service. Only user-facing steps cross the desktop pipe.
import type { Context } from "@earendil-works/chord/context";
import { type Host, type PiRoamPrincipal, until } from "@earendil-works/pi-roam/v1";
import { type Attempt, type AttemptId, CredentialSignIn, flowOf, type Said } from "@earendil-works/pi-roam/v1/auth";
import {
	BUILT_IN_PROVIDERS,
	builtInKindOf,
	COMPATIBLE_APIS,
	COMPATIBLE_TYPE,
	CompatibleKind,
} from "@earendil-works/pi-roam/v1/providers";
import { catalog } from "../plugins/translations/catalogs/zh-Hans/auth.ts";

type Output = (e: Record<string, unknown>) => void;
export type LoginTarget = {
	name: string;
	method: string;
	request?: string;
	start?: () => Promise<AttemptId>;
	provider?: string;
	save: (id: AttemptId, name?: string) => Promise<void>;
};
export function providerKind(id: string) {
	return id === COMPATIBLE_TYPE ? CompatibleKind : builtInKindOf(id);
}
export function compatibleAddress(input?: { api?: string; value?: string }) {
	const api = COMPATIBLE_APIS.find((item) => item === input?.api);
	const baseUrl = input?.value?.trim();
	if (!api || !baseUrl || baseUrl.length > 2000) throw new Error("connection");
	const address = new URL(baseUrl);
	if (
		!["https:", "http:"].includes(address.protocol) ||
		address.username ||
		address.password ||
		address.hash ||
		address.search
	)
		throw new Error("address");
	return { api, baseUrl };
}
function link(raw: string) {
	try {
		const url = new URL(raw);
		if (
			url.username ||
			url.password ||
			(url.protocol !== "https:" &&
				!(url.protocol === "http:" && ["localhost", "127.0.0.1", "[::1]"].includes(url.hostname)))
		)
			return;
		return { id: url.href, name: url.host };
	} catch {
		return;
	}
}
export function loginView(a: Attempt, target: Pick<LoginTarget, "name" | "method" | "request" | "provider">) {
	const say = (s: Said) => {
		if (s.kind === "theirs") return s.text;
		const message = catalog.messages[s.key];
		return typeof message === "string" ? message : message(target.name);
	};
	const p = a.status === "working" ? a.prompt : null;
	const links = new Map<string, string>();
	const add = (url: string) => {
		const item = link(url);
		if (item) links.set(item.id, item.name);
	};
	const notes = new Set<string>();
	let code = "",
		progress = "";
	if (a.status === "working")
		for (const n of a.notices) {
			switch (n.type) {
				case "auth_url":
					add(n.url);
					break;
				case "device_code":
					add(n.verificationUri);
					code = n.userCode;
					break;
				case "info":
					notes.add(say(n.said));
					for (const l of n.links ?? []) add(l.url);
					break;
				case "progress":
					progress = say(n.said);
					break;
			}
		}
	if (progress && !p) notes.add(progress);
	const label =
		p?.type === "secret" && target.method === "api_key" ? `输入 ${target.name} API 密钥` : p ? say(p.said) : "";
	notes.delete(label);
	return {
		id: a.attempt,
		provider: target.provider ?? "",
		method: target.method,
		request: target.request ?? "",
		name: target.name,
		status: a.status,
		prompt: p?.prompt ?? "",
		kind: p?.type ?? "",
		label,
		code,
		notes: [...notes],
		links: [...links].map(([id, name]) => ({ id, name })),
		error: a.status === "ended" ? say(a.failure.said) : "",
		options: p?.type === "select" ? p.options.map((o) => ({ id: o.option, name: say(o.label) })) : [],
	};
}
export async function desktopLogin(client: Host<PiRoamPrincipal>, ctx: Context, emit: Output) {
	const sign = await client.get(CredentialSignIn, {}, ctx);
	const watch = await sign.attempt.watch(ctx);
	let owned: { id: AttemptId; target: LoginTarget } | undefined;
	function show(a: Attempt | null) {
		if (!owned) return;
		if (a?.attempt !== owned.id) {
			owned = undefined;
			emit({ event: "login", step: null });
			return;
		}
		emit({ event: "login", step: loginView(a, owned.target) });
	}
	watch.start(async (change) => {
		if (change.kind === "value") show(change.value);
	});
	async function providers() {
		const flows = await until(sign.flows, () => true, ctx);
		const list = [{ providerType: COMPATIBLE_TYPE, name: "自定义兼容端点" }, ...BUILT_IN_PROVIDERS];
		return list.flatMap((p) => {
			const kind = providerKind(p.providerType);
			if (!kind) return [];
			const methods = flows.find((f) => f.flow === flowOf(kind))?.methods;
			return (methods ?? []).map((m) => ({
				id: p.providerType,
				name: p.name,
				method: m.method,
				browser: !!m.browser,
				apis: p.providerType === COMPATIBLE_TYPE ? [...COMPATIBLE_APIS] : [],
			}));
		});
	}
	async function start(target: LoginTarget) {
		if (owned || watch.value?.status === "working") throw new Error("busy");
		const kind = target.provider && providerKind(target.provider);
		let attempt: AttemptId;
		if (target.start) attempt = await target.start();
		else if (kind && (await providers()).some((p) => p.id === target.provider && p.method === target.method)) {
			attempt = await sign.start({ flow: flowOf(kind), method: target.method, way: { kind: "ask" } }, ctx);
		} else throw new Error("provider");
		owned = { id: attempt, target };
		if (watch.value?.attempt === attempt) show(watch.value);
	}
	async function cancel(id: string) {
		if (!owned || owned.id !== id) throw new Error("stale");
		const current = owned;
		await sign.cancel({ attempt: current.id }, ctx);
		if (owned === current) {
			owned = undefined;
			emit({ event: "login", step: null });
		}
	}
	async function respond(id: string, prompt: string, value: string) {
		const a = watch.value;
		if (!owned || owned.id !== id || a?.attempt !== id || a.status !== "working" || a.prompt?.prompt !== prompt)
			throw new Error("stale");
		if (a.prompt.type === "select" && !a.prompt.options.some((o) => o.option === value)) throw new Error("choice");
		if (a.prompt.type === "secret" && !value.trim()) throw new Error("empty");
		await sign.answer({ prompt: a.prompt.prompt, value }, ctx);
	}
	async function save(id: string, name?: string) {
		const current = owned;
		if (!current || current.id !== id || watch.value?.attempt !== id || watch.value.status !== "done")
			throw new Error("unfinished");
		const override = name?.trim();
		if (override && (current.target.request || override.length > 200 || /[\r\n]/.test(override)))
			throw new Error("name");
		await current.target.save(current.id, override || undefined);
		owned = undefined;
		emit({ event: "login", step: null });
		return current.target.request;
	}
	return {
		providers,
		start,
		respond,
		save,
		cancel,
		async close() {
			if (owned) await cancel(owned.id).catch(() => {});
			await watch.stop();
			sign.release();
		},
	};
}
