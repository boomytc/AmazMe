// Session-hosted Deliveries remote contract tracking file paths delivered by a session's agent.

import { arr, method, obj, Session, SessionId, str } from "@earendil-works/pi-roam/v1";
import { artifactsPlugin } from "./plugin.ts";

export const Delivery = obj({
	machine: str({ min: 1, max: 200 }),
	folder: str({ min: 1, max: 4096 }),
	path: str({ min: 2, max: 4096 }),
});

export const Deliveries = artifactsPlugin.remote("deliveries", {
	version: 1,
	params: { session: SessionId },
	hostAddress: ({ session }) => Session({ session }),
	admission: obj({}),
	state: { items: arr(Delivery) },
	methods: { forget: method(Delivery) },
	ticks: { read: { gives: ["items"] }, configure: { gives: ["forget"] } },
});
