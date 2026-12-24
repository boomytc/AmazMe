// The prompt templates at a send on the session's worker (`template-fill.ts`) through a real session (`testHarness`),
// working on This device in a folder of This device's home, a send expanded as the mentions plugin expands it. Pins:
// a message starting with `/name` is replaced by template `name`'s text with its arguments filled in (all used; a
// default; the unused ones on a line after it); chips in the arguments move to where their words landed, each stored
// once and expanded; a name no template has, a `/` that is not the first character, no templates thing in effect, or
// a switch turned off leaves the message as typed; of a name both the project and the user have, the project's, or the
// user's once the project switch is off; a template changed on disk is read again at the next send; the first
// message of a new session can use a template.
// Each case has its own working folder, session and worker. They can share a server (hiding a thing is local
// to the session), except those that change Pi's seeded switches and can write the user's templates.

// biome-ignore-all lint/suspicious/noTemplateCurlyInString: `${…}` here is a template's placeholder, not JavaScript's.

import assert from "node:assert/strict";
import { mkdir, mkdtemp, unlink, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { after, afterEach, before, beforeEach, describe, it } from "node:test";
import { fileURLToPath } from "node:url";
import { BACKGROUND_CONTEXT as context, until, uuidv7, Workspace, withTicks } from "@earendil-works/pi-roam/v1";
import { type MachineId, ThisDevice } from "@earendil-works/pi-roam/v1/environments";
import { INPUT_ENTRY, inputMentions, type PlacedMention } from "@earendil-works/pi-roam/v1/harness";
import type { MentionTypeName } from "@earendil-works/pi-roam/v1/mentions";
import { OneThing } from "@earendil-works/pi-roam/v1/server";
import {
	ids,
	owner,
	ROOT_CONVERSATION,
	TEST_MODEL_PROVIDER,
	type TestHarness,
	type TestServer,
	testHarness,
	testServer,
	within,
} from "@earendil-works/pi-roam/v1/testing";
import { type EntryRecord, fauxAssistantMessage } from "@earendil-works/pi-roam/v1/worker";
import { Expansion } from "@earendil-works/pi-roam/v1/worker/mentions";
import { harnessBuiltIns } from "../../../test/support.ts";
import { eventually } from "../../../test/until.ts";
import { type SkillsId, SkillsKind, type TemplatesId, TemplatesKind } from "../contract.ts";
import { SkillMention } from "../skill-mention.ts";
import { SkillsStore, TemplatesStore } from "../switches-store.ts";

/** The prompt plugin's folder, the environments plugin's and the mentions plugin's: the session's worker facets. */
const PROMPT = fileURLToPath(new URL("../", import.meta.url));
const ENVIRONMENTS = fileURLToPath(new URL("../../environments/", import.meta.url));
const MENTIONS = fileURLToPath(new URL("../../mentions/", import.meta.url));

/** The example template: a description, an argument hint, one argument and one with a default. */
const REVIEW = `---
description: Review the staged changes
argument-hint: "[focus]"
---
Review $1 for \${2:-correctness}.
`;

let t: TestServer | undefined;
let h: TestHarness | undefined;
/** The session's working folder, in This device's home. */
let work: string;

const leaveOut = harnessBuiltIns("prompt", "mentions");

const server = () => testServer({ plugins: [TEST_MODEL_PROVIDER], leaveOut, bases: "installed" }, context);
let shared: TestServer;

before(async () => {
	shared = await server();
});

after(() => shared?.close(context));

async function newFolder(on: TestServer): Promise<void> {
	t = on;
	work = await mkdtemp(join(on.home, "work-"));
}

afterEach(async () => {
	try {
		await h?.close(context);
	} finally {
		if (t !== shared) await t?.close(context);
		h = undefined;
		t = undefined;
	}
});

/** Starts the session: its worker opens, working on This device in the working folder. */
async function startSession(): Promise<void> {
	const one = await t!.host.get(OneThing, { kind: ThisDevice.name }, context);
	// This device's one thing is a machine.
	const machine = (await until(one.thing, (thing) => thing !== "", within("This device", context))) as MachineId;
	one.release();
	h = await testHarness(
		t!,
		{ plugins: [PROMPT, ENVIRONMENTS, MENTIONS], location: { machine, folder: ids.folder(work) } },
		context,
	);
}

/** Writes template `name` with `text` in `folder`: the working folder's `.pi/prompts` unless given. */
async function putTemplate(name: string, text: string, folder = join(work, ".pi/prompts")): Promise<void> {
	await mkdir(folder, { recursive: true });
	await writeFile(join(folder, `${name}.md`), text);
}

/** Writes a project skill and returns its file's path. */
async function putSkill(name: string, body: string, skills = ".pi/skills"): Promise<string> {
	const folder = join(work, skills, name);
	await mkdir(folder, { recursive: true });
	const path = join(folder, "SKILL.md");
	await writeFile(path, `---\ndescription: Does ${name}.\n---\n${body}`);
	return path;
}

/** A part of a send: words, or a chip of `type` naming `subject`, shown as "@<label>". */
type Part = string | { readonly type: MentionTypeName; readonly subject: unknown; readonly label: string };

/** A chip of skill `name`. */
const skill = (name: string): Part => ({ type: SkillMention.name, subject: { name }, label: name });

/** Sends `parts` to the main conversation as the owner, as `AgentConversation.submit` does; the input placed. */
async function send(parts: readonly Part[]): Promise<EntryRecord> {
	h!.respond([fauxAssistantMessage("ok")]);
	const harness = await h!.harness(context);
	let text = "";
	const mentions: PlacedMention[] = [];
	for (const part of parts) {
		if (typeof part === "string") text += part;
		else {
			const at = text.length;
			text += `@${part.label}`;
			mentions.push({ ...part, at, end: text.length });
		}
	}
	const { person } = await owner(t!, context);
	await h!.host.root(async (ctx) => {
		const expansion = await ctx.get(Expansion, {});
		await harness.submit(
			undefined,
			{
				text,
				requestId: uuidv7(),
				author: { kind: "person", person, name: "Owner" },
				mentions: (deadline, c) =>
					expansion.expand({ conversation: ROOT_CONVERSATION, text, mentions, deadline }, c),
			},
			ctx,
		);
	}, context);
	await harness.durable.waitForIdle(context);
	const root = await harness.durable.root(context);
	const inputs = (await root.entries({ order: "ascending" }, 100, undefined, context)).items;
	return inputs.filter(({ kind }) => kind === INPUT_ENTRY).at(-1)!;
}

/** The text of `entry`'s said text block, which the model reads after the sender block. */
const said = (entry: EntryRecord) => (entry.model![0]!.content as readonly { text?: string }[])[1]!.text;

/** Pi's prompt templates thing, which the prompt plugin seeds. */
async function pis(): Promise<TemplatesId> {
	const one = await t!.host.get(OneThing, { kind: TemplatesKind.name }, context);
	// The seeded thing of the prompt templates kind.
	return (await until(one.thing, (thing) => thing !== "", within("Pi's templates", context))) as TemplatesId;
}

describe("a message starting with a template's name", () => {
	beforeEach(() => newFolder(shared));
	beforeEach(startSession);

	it("leaves a same-name skill usable when the native command plugin is absent", async () => {
		await putSkill("team", "Custom team");
		assert.match(JSON.stringify((await send(["/team"])).model), /Custom team/);
	});

	it("switches a typed skill to AmazMe and back to Pi as its file appears and disappears", async () => {
		const review = async () => JSON.stringify((await send(["/review"])).model);
		await putSkill("review", "Pi instructions");
		assert.match(await review(), /Pi instructions/);
		const path = await putSkill("review", "AmazMe instructions", ".amazme/skills");
		await eventually(review, (text) => text.includes("AmazMe instructions") && !text.includes("Pi instructions"));
		await unlink(path);
		await eventually(review, (text) => text.includes("Pi instructions") && !text.includes("AmazMe instructions"));
	});

	it("loads a typed skill once and keeps quotes, whitespace, lines and other mentions intact", async () => {
		await putSkill("review", "Read the diff.");
		await putSkill("deploy", "Ship it.");
		const args = '  "a  b"\nsee ';
		const input = await send(["/review", args, skill("deploy")]);
		const text = said(input)!;
		assert.equal(text, `/review${args}@deploy`);
		assert.deepEqual(
			inputMentions(input).map(({ at, end, outcome }) => [text.slice(at, end), outcome]),
			[
				["/review", "expanded"],
				["@deploy", "expanded"],
			],
		);
		assert.equal(JSON.stringify(input.model).split("Read the diff.").length, 2);
	});

	it("preserves a same-name template and reserves /compact for the built-in command", async () => {
		await putTemplate("review", REVIEW);
		await putSkill("review", "Read the diff.");
		await putSkill("compact", "Shorten.");
		assert.equal(said(await send(["/review a b"])), "Review a for b.");
		for (const name of ["compact", "review"]) {
			const input = await send([`/skill:${name}`]);
			assert.deepEqual(
				inputMentions(input).map(({ subject, outcome }) => [subject, outcome]),
				[[{ name }, "expanded"]],
			);
		}
		assert.deepEqual(inputMentions(await send(["/compact"])), []);
		assert.deepEqual(inputMentions(await send(["@review"])), []);
	});

	it("is replaced by the template's text with every argument filled in", async () => {
		await putTemplate("review", REVIEW);
		assert.equal(said(await send(["/review auth.ts security"])), "Review auth.ts for security.");
	});

	it("takes the template's default for an argument not given", async () => {
		await putTemplate("review", REVIEW);
		assert.equal(said(await send(["/review auth.ts"])), "Review auth.ts for correctness.");
	});

	it("keeps the arguments the template doesn't use on a line after its text", async () => {
		await putTemplate("review", REVIEW);
		assert.equal(
			said(await send(["/review auth.ts security and be brief"])),
			"Review auth.ts for security.\nand be brief",
		);
	});

	it("moves chips in the arguments to where their words land, each stored once and expanded", async () => {
		await putTemplate("review", REVIEW);
		await putSkill("deploy", "Ship it.\n");
		await putSkill("commit", "Write it.\n");
		const input = await send(["/review ", skill("deploy"), " security ", skill("commit")]);
		const text = said(input)!;
		assert.equal(text, "Review @deploy for security.\n@commit");
		const stored = inputMentions(input);
		assert.deepEqual(
			stored.map(({ label, at, end, outcome }) => [label, text.slice(at, end), outcome]),
			[
				["deploy", "@deploy", "expanded"],
				["commit", "@commit", "expanded"],
			],
		);
	});

	it("is sent as typed when no template has the name", async () => {
		await putTemplate("review", REVIEW);
		assert.equal(said(await send(["/nope something"])), "/nope something");
	});

	it("keeps prefixes and chips on both sides of an inline template", async () => {
		await putTemplate("review", REVIEW);
		await putSkill("deploy", "Ship it.");
		await putSkill("commit", "Write it.");
		assert.equal(said(await send([" /review auth.ts"])), " Review auth.ts for correctness.");
		const input = await send([skill("deploy"), " 请看 /review ", skill("commit")]);
		const text = said(input)!;
		assert.equal(text, "@deploy 请看 Review @commit for correctness.");
		assert.deepEqual(
			inputMentions(input).map(({ at, end }) => text.slice(at, end)),
			["@deploy", "@commit"],
		);
	});

	it("resolves inline skills only after whitespace and skips unknown paths", async () => {
		await putSkill("review", "Look.");
		await putSkill("deploy", "Ship.");
		const input = await send([skill("deploy"), " /tmp/example 先 /review ", skill("deploy")]);
		const text = said(input)!;
		assert.equal(text, "@deploy /tmp/example 先 /review @deploy");
		assert.deepEqual(
			inputMentions(input).map(({ at, end }) => text.slice(at, end)),
			["@deploy", "/review", "@deploy"],
		);
		assert.deepEqual(inputMentions(await send(["xxx/review 中文/review"])), []);
		assert.equal(inputMentions(await send(["先 /review"]))[0]?.outcome, "expanded");
	});

	it("reads a template changed on disk again at the next send", async () => {
		await putTemplate("review", REVIEW);
		await send(["/review a"]);
		await putTemplate("review", "Look again at $ARGUMENTS.");
		assert.equal(said(await send(["/review the tests"])), "Look again at the tests.");
	});
});

describe("which templates a send may use", () => {
	beforeEach(() => newFolder(shared));
	beforeEach(startSession);

	it("none while no templates thing is in effect: the message is sent as typed", async () => {
		await putTemplate("review", REVIEW);
		assert.equal(said(await send(["/review auth.ts"])), "Review auth.ts for correctness.", "used before");
		const thing = await pis();
		const principal = await owner(t!, context);
		await t!.host.root(
			async (ctx) => {
				const session = await ctx.get(Workspace, { workspace: h!.workspace });
				await withTicks(session, "hide")!.hideThing({ thing, shown: false }, ctx);
			},
			context,
			{ principal },
		);
		await eventually(
			async () => said(await send(["/review auth.ts"])),
			(text) => text === "/review auth.ts",
		);
	});
});

describe("which templates a send may use with Pi's switches changed", () => {
	beforeEach(async () => newFolder(await server()));
	beforeEach(startSession);

	it("does not invoke a disabled project skill even if its command is typed manually", async () => {
		await putSkill("review", "Read the diff.");
		assert.equal(inputMentions(await send(["/review"]))[0]?.outcome, "expanded");
		const one = await t!.host.get(OneThing, { kind: SkillsKind.name }, context);
		const thing = (await until(one.thing, (id) => id !== "", within("skills", context))) as SkillsId;
		await (await t!.host.get(SkillsStore, {}, context)).set({ thing, switches: { project: false } }, context);
		await eventually(
			async () => inputMentions(await send(["/review"])),
			(mentions) => mentions.length === 0,
		);
	});

	it("not a project template once the project switch is off", async () => {
		await putTemplate("review", REVIEW);
		assert.equal(said(await send(["/review auth.ts"])), "Review auth.ts for correctness.", "used before");
		const thing = await pis();
		await (await t!.host.get(TemplatesStore, {}, context)).set({ thing, switches: { project: false } }, context);
		await eventually(
			async () => said(await send(["/review auth.ts"])),
			(text) => text === "/review auth.ts",
		);
	});

	it("expands AmazMe templates first within each scope and keeps Pi-only commands", async () => {
		await putTemplate("review", "Pi project");
		await putTemplate("review", "AmazMe project", join(work, ".amazme/prompts"));
		await putTemplate("review", "Pi user", join(t!.home, ".config/pi/prompts"));
		await putTemplate("review", "AmazMe user", join(t!.home, ".config/amazme/prompts"));
		await putTemplate("legacy", "Pi only", join(t!.home, ".config/pi/prompts"));
		assert.equal(said(await send(["/review"])), "AmazMe project");
		assert.equal(said(await send(["/legacy"])), "Pi only");
		await (await t!.host.get(TemplatesStore, {}, context)).set(
			{ thing: await pis(), switches: { project: false } },
			context,
		);
		await eventually(
			async () => said(await send(["/review"])),
			(text) => text === "AmazMe user",
		);
	});

	it("the user's template of a name the project has too, once the project switch is off", async () => {
		await putTemplate("review", "The project's review of $1.");
		await putTemplate("review", "The user's review of $1.", join(t!.home, ".config/pi/prompts"));
		assert.equal(said(await send(["/review auth.ts"])), "The project's review of auth.ts.", "the project's first");
		const thing = await pis();
		await (await t!.host.get(TemplatesStore, {}, context)).set({ thing, switches: { project: false } }, context);
		await eventually(
			async () => said(await send(["/review auth.ts"])),
			(text) => text === "The user's review of auth.ts.",
		);
	});
});

describe("a new session", () => {
	beforeEach(() => newFolder(shared));

	it("the first message of a new session can use a template", async () => {
		await putTemplate("review", REVIEW);
		await startSession();
		assert.equal(said(await send(["/review naming"])), "Review naming for correctness.");
	});
});
