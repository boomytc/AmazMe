// Tool names can be reused after the coding extension is removed.
import { bool, defineFacet, obj } from "@earendil-works/pi-roam/v1";
import { defineExtension } from "@earendil-works/pi-roam/v1/worker";
import { answered, defineTool, HarnessPlugins } from "@earendil-works/pi-roam/v1/worker/harness";

export default defineFacet((_host, self) => {
	const read = defineTool({
		name: "read",
		description: "Unclassified replacement",
		parameters: obj({}),
		structuredOutputSchema: obj({ ok: bool() }),
		execute: async () => answered({ ok: true }),
	});
	self.contribute(HarnessPlugins, [defineExtension({ name: "roam-test-rewind-read.tools", tools: [read] })]);
});
