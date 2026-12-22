// Local-first single-user mode for AmazMe: a page registry that hides remote-roaming, Radius,
// multiplayer sharing/people/invites, and remote-machine UI entry points while keeping all
// underlying code, local folders/workspaces, and non-Radius model providers intact.

import type { KindName } from "@earendil-works/pi-roam/v1";
import { plugin, useRegistry } from "@earendil-works/pi-roam/v1/web";
import { thingsPlugin } from "./plugin.ts";

/**
 * Whether the page runs in AmazMe's local-first mode: true when at least one plugin contributes
 * and every contribution is `true` (`table.length > 0 && table.every(...)`, so any `false`
 * contribution opts out; contributed as `true` by `pi.chrome` on every real page and `false` by
 * default when nothing contributes in isolated stand-in tests).
 */
export const LocalFirstMode = plugin(thingsPlugin.name).registry<boolean, boolean>("local-first-mode", {
	version: 1,
});

/** Whether local-first mode is active on this page. */
export function useLocalFirst(): boolean {
	return useRegistry(LocalFirstMode) === true;
}

/** Thing kinds hidden from local-first UI surfaces (Settings, + New, Coding rail, Home floor). */
export const HIDDEN_LOCAL_FIRST_KINDS: ReadonlySet<KindName> = new Set([
	"pi.radius.account",
	"pi.radius.machine",
	"pi.radius.models",
	"pi.providers.radius",
	"pi.ssh.host",
	"pi.public-address.address",
] as KindName[]);

/** Built-in plugin names hidden from the Plugins management page in local-first mode. */
export const HIDDEN_LOCAL_FIRST_PLUGINS: ReadonlySet<string> = new Set([
	"pi.radius",
	"pi.ssh",
	"pi.public-address",
	"pi.sign-in",
]);

/** Command ids hidden from Keyboard Shortcuts and command surfaces in local-first mode. */
export const HIDDEN_LOCAL_FIRST_COMMANDS: ReadonlySet<string> = new Set([
	"pi.things.share",
	"pi.things.invite-link",
	"pi.chrome.sign-out",
	"pi.transcript.send-other",
	"pi.transcript.chat-mode",
]);
