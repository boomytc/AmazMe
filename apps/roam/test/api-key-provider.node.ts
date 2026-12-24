// A built-in model provider signed in with an API key, made as its owner makes one: the sign-in's question answered, the
// finished sign-in handed to the make. Nothing leaves the machine: the key is only kept.

import {
	BACKGROUND_CONTEXT as context,
	type KindName,
	type ThingId,
	until,
	type WorkspaceId,
} from "@earendil-works/pi-roam/v1";
import { CredentialSignIn, flowOf } from "@earendil-works/pi-roam/v1/auth";
import { BUILT_IN_PROVIDERS, builtInKindOf } from "@earendil-works/pi-roam/v1/providers";
import { caseServer, owner, type TestServer, thingsStore, within } from "@earendil-works/pi-roam/v1/testing";
import type { CodingWorld } from "./coding-world.ts";

/** A provider of built-in kind `kind` named `name` at `workspace`, signed in with an API key; its thing. */
export async function apiKeyProvider(workspace: WorkspaceId, kind: KindName, name: string): Promise<ThingId> {
	return providerAt(caseServer(), workspace, kind, name);
}

/** A page test passes its own server instead of a component case’s server. */
async function providerAt(server: TestServer, workspace: WorkspaceId, kind: KindName, name: string): Promise<ThingId> {
	const person = await owner(server, context);
	return server.host.root(
		async (ctx) => {
			const signIn = await ctx.get(CredentialSignIn, {});
			const attempt = await signIn.start({ flow: flowOf({ name: kind }), method: "api_key" }, ctx);
			const asked = await until(
				signIn.attempt,
				(now) => now?.attempt === attempt && now.status === "working" && now.prompt?.type === "secret",
				within("fixture key", ctx),
			);
			if (asked?.status !== "working") throw new Error("no question");
			await signIn.answer({ prompt: asked.prompt!.prompt, value: "test-key" }, ctx);
			await until(
				signIn.attempt,
				(now) => now?.attempt === attempt && now.status === "done",
				within("fixture accepted", ctx),
			);
			const things = await thingsStore(server.host, ctx);
			return things.make(
				{ kind, workspace, name, input: { attempt }, by: { kind: "person", person: person.person } },
				ctx,
			);
		},
		context,
		{ principal: person },
	);
}

export async function makeProvider(w: CodingWorld, provider: "anthropic" | "typesafe" | "deepseek") {
	const kind = builtInKindOf(provider)!;
	return providerAt(
		w.page.server,
		w.pi,
		kind.name,
		BUILT_IN_PROVIDERS.find(({ providerType }) => providerType === provider)!.name,
	);
}
