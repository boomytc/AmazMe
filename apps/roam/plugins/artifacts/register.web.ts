// React hook subscribing to a session's Deliveries list and exposing its forget mutation.

import type { SessionId, Static } from "@earendil-works/pi-roam/v1";
import { useAction, useHeld } from "@earendil-works/pi-roam/v1/web";
import { Deliveries, type Delivery } from "./register.ts";

const ITEMS = ["items"] as const;

export function useDeliveries(session: SessionId) {
	const hold = useHeld(Deliveries, { session }, ITEMS);
	const editor = hold.kind === "ready" ? hold.held.can.configure : undefined;
	const action = useAction(editor);
	if (hold.kind !== "ready")
		return {
			rows: [],
			message: hold.kind === "loading" ? "正在读取会话交付…" : "会话交付不可用，请检查权限或稍后重试。",
		};
	return {
		rows: hold.held.data.items,
		forget: editor
			? async (item: Static<typeof Delivery>) => {
					const res = await action.overlap((context) => editor.forget(item, context));
					if (res.kind === "failed") throw new Error(res.error);
				}
			: undefined,
	};
}
