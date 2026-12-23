// Personal preferences owned by the chrome.

import { oneOf, str } from "@earendil-works/pi-roam/v1";
import { chromePlugin } from "./plugin.ts";

/** The person's appearance choice, not the scheme resolved by the device. */
export const Theme = chromePlugin.preference<"system" | "light" | "dark">("theme", {
	version: 1,
	schema: oneOf("system", "light", "dark"),
	default: "system",
});

/** Only a small, re-encoded JPEG is stored. The empty string restores initials. */
export const Avatar = chromePlugin.preference<string>("avatar", {
	version: 1,
	schema: str({ max: 96 * 1024, pattern: "^(?:data:image/jpeg;base64,/9j/[A-Za-z0-9+/]+={0,2})?$" }),
	default: "",
});
