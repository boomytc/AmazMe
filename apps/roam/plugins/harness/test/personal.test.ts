// The personal workspace exposes only the local subset of the places tools to agents.

import assert from "node:assert/strict";
import { it } from "node:test";
import { shareWorld } from "./share-world.ts";

it("personal workers expose local tools and questions without collaboration tools", async () => {
	const world = await shareWorld(true);
	try {
		const answer = await world.script(`
			const has = (name) => {
				try { return typeof tools["pi__things__workspace__" + name] === "function"; }
				catch (error) { if (String(error).includes("does not exist")) return false; throw error; }
			};
			return { local: has("things"), ask: has("ask"), invite: has("invite"), grant: has("set_role"), group: has("make_group") };
		`);
		assert.deepEqual(answer, { local: true, ask: true, invite: false, grant: false, group: false });
	} finally {
		await world.close();
	}
});
