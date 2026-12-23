import { globSync, readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
/**
 * The test files under `root` matching `include` that need a fresh module graph: those that mock modules
 * (`vi.mock`, `vi.doMock`), whose mocks a worker shared by several files (`isolate: false`) would keep for the files
 * after them, and those that say so in a line `// vitest: isolated (<why>)` (they rely on module state no other file
 * touched). They run isolated in a project of their own and the rest share workers; a file moves by itself.
 */
export function isolatedTestFiles(root: string, include: readonly string[]): string[] {
	return globSync([...include], { cwd: root, exclude: (file) => file.includes("node_modules") }).filter((file) =>
		/\bvi\.(?:mock|doMock)\(|^\/\/ vitest: isolated\b/m.test(readFileSync(`${root}/${file}`, "utf8")),
	);
}

/** The setup file that resets the process between test files sharing a worker (`vitest.shared-setup.ts`). */
export const SHARED_WORKER_SETUP = fileURLToPath(new URL("./vitest.shared-setup.ts", import.meta.url));
