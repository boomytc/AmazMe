// Unit and integration tests for pi.artifacts manifest, delivery validation, and SQLite reference guard.

import assert from "node:assert/strict";
import { lstat, mkdir, mkdtemp, readFile, realpath, rename, rm, symlink, writeFile } from "node:fs/promises";
import { tmpdir, userInfo } from "node:os";
import { basename, dirname, join } from "node:path";
import { DatabaseSync } from "node:sqlite";
import { afterEach, describe, it } from "node:test";
import { openNodeSqliteDatabase } from "@earendil-works/chord/sqlite/node";
import { BACKGROUND_CONTEXT as ctx, openStore, sqliteBackend } from "@earendil-works/pi-roam/v1";
import { type MachineId, ThisDevice } from "@earendil-works/pi-roam/v1/environments";
import { OneThing } from "@earendil-works/pi-roam/v1/server";
import { ids, ROOT_CONVERSATION } from "@earendil-works/pi-roam/v1/testing";
import { sessionsServer, withMachines } from "../../../test/sessions-server.ts";
import { TestBox } from "../../../test/test-machine.ts";
import { BY } from "../../../test/things/kind-server.ts";
import { checkSessionReferences } from "../guard.ts";
import { artifactsPlugin } from "../plugin.ts";
import { validDelivery } from "../register.worker.ts";
import { inspectOwned, trashAdapter, trashOwned } from "../trash.ts";

it(
	"checks a real scratch file and refuses changes, links and Git folders before cleanup",
	{ skip: process.platform !== "darwin" || process.getuid?.() === 0 },
	async () => {
		const tmp = await realpath(await mkdtemp(join(tmpdir(), "amazme-artifact-")));
		try {
			const root = join(tmp, "scratch", crypto.randomUUID());
			await mkdir(root, { recursive: true, mode: 0o700 });
			const file = join(root, "report.txt");
			await writeFile(file, "draft");
			const { fingerprint, size } = await inspectOwned(root, "report.txt");
			assert.equal(size, 5);
			await assert.rejects(inspectOwned(root, "report.txt", ""));
			assert.equal((await inspectOwned(root, "report.txt", fingerprint)).size, size);
			await writeFile(file, "other session");
			await assert.rejects(inspectOwned(root, "report.txt", fingerprint), /已保留原件/);
			await symlink(file, join(root, "other.txt"));
			await assert.rejects(inspectOwned(root, "other.txt"));
			await mkdir(join(root, ".git"));
			await assert.rejects(inspectOwned(root, "report.txt"), /Git/);
			assert.equal(await readFile(file, "utf8"), "other session");
		} finally {
			await rm(tmp, { recursive: true, force: true });
		}
	},
);

it(
	"moves only the verified scratch file into macOS Trash and restores the same file",
	{ skip: process.platform !== "darwin" || process.env.AMAZME_LIVE_TRASH !== "1" },
	async () => {
		const tmp = await realpath(await mkdtemp(join(tmpdir(), "amazme-trash-")));
		try {
			const root = join(tmp, "scratch", crypto.randomUUID());
			await mkdir(root, { recursive: true, mode: 0o700 });
			const name = `AmazMe 验收 ${crypto.randomUUID()}.txt`;
			const file = join(root, name);
			const sibling = join(root, "keep.txt");
			await writeFile(file, "first");
			await writeFile(sibling, "keep");
			const { fingerprint: stale } = await inspectOwned(root, name);
			const text = crypto.randomUUID();
			await writeFile(file, text);
			await assert.rejects(trashOwned(root, name, stale), /已保留原件/);
			const original = await lstat(file);
			const { fingerprint: mark } = await inspectOwned(root, name);
			const receipt = await trashOwned(root, name, mark);
			assert.equal(dirname(receipt), join(userInfo().homedir, ".Trash"));
			assert.equal(basename(receipt).slice(17), name);
			const moved = await lstat(receipt);
			assert.deepEqual([moved.dev, moved.ino], [original.dev, original.ino]);
			assert.equal(await readFile(receipt, "utf8"), text);
			await assert.rejects(lstat(file), { code: "ENOENT" });
			await rename(receipt, file);
			assert.equal(await readFile(file, "utf8"), text);
			assert.equal(await readFile(sibling, "utf8"), "keep");
		} finally {
			await rm(tmp, { recursive: true, force: true });
		}
	},
);

describe("pi.artifacts manifest & maker", () => {
	it("omits version in shipped plugin.json and matches plugin.ts name", async () => {
		const manifestText = await readFile(new URL("../plugin.json", import.meta.url), "utf8");
		const parsed = JSON.parse(manifestText) as Record<string, unknown>;
		assert.equal("version" in parsed, false, "shipped plugin.json must omit version");
		assert.equal(parsed.name, "pi.artifacts");
		assert.equal(typeof parsed.title, "string");
		assert.equal(typeof parsed.description, "string");
		assert.ok(Array.isArray(parsed.requires));
		assert.equal(artifactsPlugin.name, "pi.artifacts");
	});
});

describe("pi.artifacts validDelivery", () => {
	it("accepts clean absolute POSIX paths strictly inside the session folder", () => {
		assert.equal(validDelivery("/tmp/work", "/tmp/work/report.md"), true);
		assert.equal(validDelivery("/tmp/work/", "/tmp/work/sub/report.md"), true);
		assert.equal(validDelivery("/", "/report.md"), true);
	});

	it("rejects traversal, non-canonical paths, sibling prefix tricks, control chars, and non-POSIX paths", () => {
		assert.equal(validDelivery("/tmp/work", "/tmp/work"), false);
		assert.equal(validDelivery("/tmp/work", "/tmp/work2/report.md"), false);
		assert.equal(validDelivery("/tmp/work", "/tmp/work/../work/report.md"), false);
		assert.equal(validDelivery("/tmp/work", "/tmp/work/./report.md"), false);
		assert.equal(validDelivery("/tmp/work", "/tmp/work//report.md"), false);
		assert.equal(validDelivery("/tmp/work", "/tmp/work/dir/"), false);
		assert.equal(validDelivery("/tmp/work", "/tmp/work/bad\\name.md"), false);
		assert.equal(validDelivery("/tmp/work", "/tmp/work/bad\u202ename.md"), false);
		assert.equal(validDelivery("C:\\work", "C:\\work\\report.md"), false);
		assert.equal(validDelivery("/tmp/work", `/tmp/work/${"a".repeat(4100)}`), false);
	});
});

describe("pi.artifacts guard 1.11.0 sessions SQLite schema regression", () => {
	const cleanups: (() => Promise<void>)[] = [];

	afterEach(async () => {
		for (const fn of cleanups.splice(0).reverse()) await fn();
	});

	async function startSessionsStoreHost() {
		const s = await sessionsServer(ctx, await withMachines(ctx), "none");
		const rawDb = new DatabaseSync(s.n.world.path);
		const store = await openStore(sqliteBackend(await openNodeSqliteDatabase(s.n.world.path)), ctx);
		cleanups.push(async () => {
			await store.close(ctx);
			rawDb.close();
			await s.close();
		});
		const device = await s.n.host.get(OneThing, { kind: ThisDevice.name }, ctx);
		const m1 = device.thing.value as MachineId;
		device.release();
		const m2 = (await s.n.things.make(
			{ kind: TestBox.name, workspace: s.n.pi, name: "box-2", input: {}, by: BY },
			ctx,
		)) as unknown as MachineId;
		return { s, rawDb, store, m1, m2 };
	}

	it("succeeds against real 1.11.0 sessions tables when folder is exclusively owned and idle", async () => {
		const { s, store, m1, m2 } = await startSessionsStoreHost();
		const folder = await s.folder("session-1");

		const s1 = await s.session("s1", { location: { kind: "folder", location: { machine: m1, folder } } });
		// Another session using the same path on a DIFFERENT machine must not block s1.
		await s.session("s2", { location: { kind: "folder", location: { machine: m2, folder } } });

		const verified = await checkSessionReferences(store, s1, { machine: m1, folder }, ctx);
		assert.deepEqual(verified, { machine: m1, folder });
	});

	it("blocks when the session is busy, has another location, or another session/settings/conversation references the folder", async () => {
		const { s, rawDb, store, m1 } = await startSessionsStoreHost();
		const folder = await s.folder("session-1");
		const childFolder = await s.folder("session-1/nested");
		const otherFolder = await s.folder("session-2");

		const s1 = await s.session("s1", { location: { kind: "folder", location: { machine: m1, folder } } });
		const s2 = await s.session("s2", {
			location: { kind: "folder", location: { machine: m1, folder: otherFolder } },
		});
		const a1 = await s.agentOf(s1);
		const a2 = await s.agentOf(s2);
		const ann = await s.n.person("Ann");

		// 1) Busy session in Agents table -> blocked
		rawDb.prepare('UPDATE "pi.sessions.store:pi.sessions.agents" SET busy = 1 WHERE session = ?').run(s1);
		await assert.rejects(checkSessionReferences(store, s1, { machine: m1, folder }, ctx), /会话仍有运行中的任务/);

		// Clear busy state
		rawDb.prepare('UPDATE "pi.sessions.store:pi.sessions.agents" SET busy = 0 WHERE session = ?').run(s1);
		await checkSessionReferences(store, s1, { machine: m1, folder }, ctx);

		// 2) Another session's Settings override references a nested subfolder -> blocked
		await s.n.holding(ann, s2, a2, (ref, callCtx) =>
			ref.moveLocation!(
				{ conversation: ROOT_CONVERSATION, location: { machine: m1, folder: childFolder } },
				callCtx,
			),
		);
		await assert.rejects(
			checkSessionReferences(store, s1, { machine: m1, folder }, ctx),
			/其他会话（可能已归档）仍使用此目录，已保护/,
		);

		// Move s2 back to otherFolder, but report a conversation on s2 still referencing folder
		await s.n.holding(ann, s2, a2, (ref, callCtx) =>
			ref.moveLocation!(
				{ conversation: ROOT_CONVERSATION, location: { machine: m1, folder: otherFolder } },
				callCtx,
			),
		);
		rawDb
			.prepare(
				'INSERT INTO "pi.sessions.store:pi.sessions.conversations" ("$v", agentThing, conversation, name, model, "model$v", location, "location$v", run, "run$v", lastActivityAt, archived, subagent, forked) VALUES (1, ?, ?, ?, ?, 1, ?, 1, ?, 1, 1, 0, 0, 0)',
			)
			.run(a2, ROOT_CONVERSATION, "main", "null", JSON.stringify({ machine: m1, folder }), '{"kind":"idle"}');
		await assert.rejects(
			checkSessionReferences(store, s1, { machine: m1, folder }, ctx),
			/其他会话（可能已归档）仍使用此目录，已保护/,
		);

		// Clear s2 conversation reference; add a secondary conversation on s1 pointing elsewhere -> blocked
		rawDb
			.prepare(
				'UPDATE "pi.sessions.store:pi.sessions.conversations" SET location = ? WHERE agentThing = ? AND conversation = ?',
			)
			.run(JSON.stringify({ machine: m1, folder: otherFolder }), a2, ROOT_CONVERSATION);
		rawDb
			.prepare(
				'INSERT INTO "pi.sessions.store:pi.sessions.conversations" ("$v", agentThing, conversation, name, model, "model$v", location, "location$v", run, "run$v", lastActivityAt, archived, subagent, forked) VALUES (1, ?, ?, ?, ?, 1, ?, 1, ?, 1, 1, 0, 1, 0)',
			)
			.run(a1, ids.conversation("2"), "helper", "null", "null", '{"kind":"idle"}');
		await s.n.holding(ann, s1, a1, (ref, callCtx) =>
			ref.moveLocation!(
				{ conversation: ids.conversation("2"), location: { machine: m1, folder: otherFolder } },
				callCtx,
			),
		);
		await assert.rejects(checkSessionReferences(store, s1, { machine: m1, folder }, ctx), /本会话另有工作目录/);
	});
});

it("exposes no disk cleanup fallback outside macOS", () => {
	assert.equal(trashAdapter("linux"), undefined);
	assert.equal(trashAdapter("win32"), undefined);
	assert.equal(typeof trashAdapter("darwin"), "function");
});
