// The session side tab label, shared across languages.

import { swarmPlugin } from "./plugin.ts";

const title = { swarmTitle: "Swarm" };
export const messages = swarmPlugin.messages({
	en: title,
	"zh-Hans": title,
	"zh-Hant": title,
	de: title,
	es: title,
	fr: title,
	ja: title,
	ko: title,
});
