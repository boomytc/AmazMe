// What the tour reads of the reader's Pi (`tour-facts.ts`, `useTourFacts`), on the owner's real Pi (`tour-world.tsx`): a
// provider reaching new sessions and the defaults' model; no session made reads every session fact false; a live
// session's agent; a session gone (removed) reads gone; a fact changes live (the agent come); and nothing read is left
// unused (the page fails a case on such a warning).
// roam-test: plugins src/api/v1/testing/faux-model-provider

import assert from "node:assert/strict";
import { describe, it } from "node:test";
import type { WorkspaceId } from "@earendil-works/pi-roam/v1";
import { builtInKindOf, type ProviderId } from "@earendil-works/pi-roam/v1/providers";
import { SessionWorkspace } from "@earendil-works/pi-roam/v1/sessions";
import { type GlobalThings, GlobalThingsOf } from "@earendil-works/pi-roam/v1/web/home";
import { waitFor } from "@testing-library/dom";
import { apiKeyProvider } from "../../../test/api-key-provider.node.ts";
import { type TourFacts, useTourFacts } from "../tour-facts.ts";
import { modelOf, setModel, tourPage } from "./tour-world.tsx";

/** The facts as the probe draws them: a fact still read as `"loading"`, the session by kind. */
function drawn(facts: TourFacts) {
	return {
		provider: facts.provider ?? "loading",
		defaultsModel: facts.defaultsModel ?? "loading",
		session: facts.session ?? "loading",
		agent: facts.agent ?? "loading",
		sessionFact: facts.sessionFact.kind,
	};
}

/** What the probe draws (see `drawn`). */
type Drawn = ReturnType<typeof drawn>;

/** The reader's facts at Pi `pi` for `tour` (its session), drawn into the page. */
function Probe({ pi, tour }: { readonly pi: WorkspaceId; readonly tour: WorkspaceId | null }) {
	return <GlobalThingsOf pi={pi}>{(global) => <Facts pi={pi} tour={tour} global={global} />}</GlobalThingsOf>;
}
function Facts({
	pi,
	tour,
	global,
}: {
	readonly pi: WorkspaceId;
	readonly tour: WorkspaceId | null;
	readonly global: GlobalThings;
}) {
	return <output data-facts={JSON.stringify(drawn(useTourFacts(pi, tour, global)))} />;
}

/** What the probe draws now (`undefined`: nothing yet). */
function now(): Drawn | undefined {
	const text = document.querySelector<HTMLElement>("[data-facts]")?.dataset.facts;
	// The probe wrote it from a `Drawn`.
	return text === undefined ? undefined : (JSON.parse(text) as Drawn);
}

/** What the probe draws, once nothing is read any more. */
async function settled(): Promise<Drawn> {
	return waitFor(() => {
		const facts = now();
		assert.ok(facts !== undefined, "drawn");
		assert.ok(
			Object.values(facts).every((value) => value !== "loading"),
			`read: ${JSON.stringify(facts)}`,
		);
		return facts;
	});
}

/** Every fact as no session makes them. */
const NO_SESSION = {
	session: false,
	agent: false,
	sessionFact: "none",
};

/** The page of a Pi with a provider and a model, and the tour's session (its agent made with it). */
const withSession = () =>
	tourPage({ builtIns: ["things", "home"] }, async ({ place, pi }) => ({
		session: await place("My first session", pi, SessionWorkspace),
	}));

describe("the tour's facts", () => {
	it("reads a provider reaching new sessions and the defaults' model", async () => {
		const { page } = await tourPage({ builtIns: ["things", "home"] });
		page.render(<Probe pi={page.pi} tour={null} />);
		assert.deepEqual(await settled(), { provider: true, defaultsModel: true, ...NO_SESSION });
	});

	it("reads no provider and no model, and every session fact false without a session", async () => {
		const { page } = await tourPage({ provider: null, builtIns: ["things", "home"] });
		page.render(<Probe pi={page.pi} tour={null} />);
		assert.deepEqual(await settled(), { provider: false, defaultsModel: false, ...NO_SESSION });
	});

	it("counts a provider without chat models but rejects a stale default", async () => {
		const { page } = await tourPage({ provider: null, builtIns: ["things", "home"] });
		const provider = (await apiKeyProvider(page.pi, builtInKindOf("typesafe")!.name, "TypeSafe")) as ProviderId;
		await setModel(page, modelOf(provider));
		page.render(<Probe pi={page.pi} tour={null} />);
		assert.deepEqual(await settled(), { provider: true, defaultsModel: false, ...NO_SESSION });
	});

	it("reads a live session's agent", async () => {
		const { page, session } = await withSession();
		page.render(<Probe pi={page.pi} tour={session} />);
		const facts = await settled();
		assert.deepEqual([facts.session, facts.agent, facts.sessionFact], [true, true, "live"]);
	});

	it("reads a session the reader can't hold any more as gone", async () => {
		const { page, session } = await withSession();
		await page.things.removeWorkspace({ workspace: session });
		page.render(<Probe pi={page.pi} tour={session} />);
		const facts = await settled();
		assert.deepEqual([facts.session, facts.sessionFact, facts.agent], [false, "gone", false]);
	});

	it("follows a fact live: the session's agent come", async () => {
		const { page, session } = await withSession();
		// Archived at first: a session's agent lives as long as it does, so it comes with the session brought back.
		await page.things.setArchived({ parent: page.pi, workspace: session, archived: true });
		page.render(<Probe pi={page.pi} tour={session} />);
		assert.equal((await settled()).agent, false);
		await page.things.setArchived({ parent: page.pi, workspace: session, archived: false });
		await waitFor(() => assert.equal(now()?.agent, true));
	});
});
