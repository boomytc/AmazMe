// Session-hosted Ledger remote contract storing per-delivery custody marks and fingerprints.

import { arr, method, obj, Session, SessionId, str } from "@earendil-works/pi-roam/v1";
import { artifactsPlugin } from "./plugin.ts";
import { Delivery } from "./register.ts";

export const Ledger = artifactsPlugin.remote("custody", {
	version: 1,
	params: { session: SessionId },
	hostAddress: ({ session }) => Session({ session }),
	admission: obj({}),
	state: {},
	methods: {
		list: method(obj({}), arr(obj({ item: Delivery, mark: str() }))),
		change: method(obj({ item: Delivery, expected: str(), next: str() })),
	},
});
