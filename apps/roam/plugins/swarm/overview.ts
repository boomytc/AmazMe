// One source of truth for model-authored highlights and the evidence behind the final result.
import { invalid } from "@earendil-works/pi-roam/v1";
import type { Board } from "./swarm.ts";

type Presentation = Pick<Board, "layout" | "highlights">;
function distinct(items: readonly unknown[]) {
	return items.length > 0 && new Set(items).size === items.length;
}

export function updateOverview(b: Board, { layout, highlights }: Presentation) {
	if (!layout && !highlights) throw invalid("args", "Provide highlights or layout");
	if (layout && (!distinct(layout.sections) || (layout.fields && !distinct(layout.fields))))
		throw invalid("args", "Use distinct overview sections and fields");
	if (highlights) {
		if (b.phase === "finished") throw invalid("args", "A completed run only accepts layout changes");
		const { sources, result, risk, decision } = highlights;
		if (
			!distinct(sources) ||
			sources.length > 12 ||
			sources.some((n) => !b.posts[n - 1]) ||
			![result, risk, decision].some((s) => s?.trim())
		)
			throw invalid("args", "Cite real board posts for the highlights");
		b.highlights = highlights;
	}
	if (layout) b.layout = layout;
}

// A closing summary supersedes the progress text, not an outstanding risk or decision.
// Keep cited evidence first, then include the latest completed report from each author.
export function closingHighlights(b: Board, summary: string) {
	const fields = b.highlights;
	const sources = new Set(fields?.sources);
	const seen = new Set<string>();
	for (let i = b.posts.length - 1; i >= 0 && sources.size < 12; i--) {
		const p = b.posts[i]!;
		if (p.kind !== "result" || seen.has(p.agent)) continue;
		seen.add(p.agent);
		if (p.state === "done" || p.state === undefined) sources.add(p.seq);
	}
	if (!sources.size) return;
	const text = Array.from(summary.trim());
	return {
		result: text.length <= 300 ? text.join("") : `${text.slice(0, 299).join("")}…`,
		...(fields?.risk ? { risk: fields.risk } : {}),
		...(fields?.decision ? { decision: fields.decision } : {}),
		sources: [...sources].sort((a, b) => a - b),
	};
}
