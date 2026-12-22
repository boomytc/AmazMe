// Server-hosted Lifecycle remote contract for previewing and applying artifact custody and trash actions.

import { arr, int, method, obj, Server, SessionId, type Static, str } from "@earendil-works/pi-roam/v1";
import { artifactsPlugin } from "./plugin.ts";

const Candidate = obj({
	path: str(),
	bytes: int(),
	problem: str(),
	status: str(),
});

const Preview = obj({ token: str(), items: arr(Candidate) });
export type Plan = Static<typeof Preview>;

export const Lifecycle = artifactsPlugin.remote("lifecycle", {
	version: 1,
	params: { session: SessionId },
	hostAddress: () => Server(),
	admission: obj({}),
	state: {},
	methods: {
		preview: method(obj({ path: str() }), Preview),
		apply: method(obj({ token: str(), paths: arr(str()), action: str() }), obj({ done: arr(str()), error: str() })),
	},
});
