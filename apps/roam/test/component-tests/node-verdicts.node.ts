// Node's own verdicts on the pairs `component-assert.test.tsx` makes in the page.
import assert from "node:assert/strict";
import { others, pairs, verdicts } from "./values.ts";

export async function nodeVerdicts(count: number): Promise<string> {
	return verdicts(assert, pairs(count));
}

export async function nodeOthers(): Promise<readonly string[]> {
	return others(assert);
}
