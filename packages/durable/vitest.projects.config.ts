// This checkout does not ship the upstream monorepo's root Vitest projects.
import { defineConfig, mergeConfig } from "vitest/config";
import base from "./vitest.config.ts";

export default defineConfig({
	test: {
		projects: [
			"vitest.config.ts",
			mergeConfig(base, {
				test: {
					name: "durable-evicting",
					env: { PI_DURABLE_DOCUMENT_RETENTION_MS: "0" },
					// Only repeat suites that exercise Session document retention.
					exclude: [
						"test/codemode-imports.test.ts",
						"test/env-*.test.ts",
						"test/images-*.test.ts",
						"test/sqlite-commit*.test.ts",
						"test/storage-runtime-boundary.test.ts",
						"test/tool-args-typebox.test.ts",
						"test/tools-images*.test.ts",
					],
				},
			}),
			"vitest.store.config.ts",
			"vitest.isolated.config.ts",
			"test-workers/vitest.config.ts",
		],
	},
});
