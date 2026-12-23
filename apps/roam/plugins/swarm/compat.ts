// New workers still read boards and links created before the plugin split.

import { plugin } from "@earendil-works/pi-roam/v1";
export const persisted = plugin("pi.subagents");
