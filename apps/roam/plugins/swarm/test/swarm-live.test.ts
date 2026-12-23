// Paid, opt-in smoke test. Only this synthetic session is routed to the live provider.
import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { existsSync, mkdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { it } from "node:test";
import { fileURLToPath } from "node:url";
import type { FauxResponseFactory } from "@earendil-works/pi-ai";
import { BACKGROUND_CONTEXT as ctx, until, uuidv7 } from "@earendil-works/pi-roam/v1";
import { type MachineId, ThisDevice } from "@earendil-works/pi-roam/v1/environments";
import { OneThing } from "@earendil-works/pi-roam/v1/server";
import {
	ids,
	owner,
	ROOT_CONVERSATION,
	TEST_MODEL_PROVIDER,
	testHarness,
	testServer,
} from "@earendil-works/pi-roam/v1/testing";
import { loadProvider } from "@earendil-works/pi-roam/v1/worker";
import { Expansion } from "@earendil-works/pi-roam/v1/worker/mentions";
import { SwarmLink } from "../swarm.ts";
import { SwarmDoc } from "../swarm-doc.ts";

it(
	"runs /swarm through DeepSeek with automatic handoff and final synthesis",
	{ skip: process.env.AMAZME_LIVE_SWARM !== "1", timeout: 180000 },
	async (t) => {
		const apiKey = process.env.DEEPSEEK_API_KEY;
		assert.ok(apiKey);
		const provider = await loadProvider("deepseek");
		assert.ok(provider);
		const model = provider.getModels().find((m) => m.id === "deepseek-flash");
		assert.ok(model);
		assert.equal(model.baseUrl, "https://api.deepseek.com");
		const server = await testServer({ plugins: [TEST_MODEL_PROVIDER] }, ctx);
		const one = await server.host.get(OneThing, { kind: ThisDevice.name }, ctx);
		const machine = (await until(one.thing, (v) => v !== "", ctx)) as MachineId;
		one.release();
		const isolated = process.env.AMAZME_SWARM_WORKTREES === "1";
		const cwd = isolated ? join(server.home, "checkout") : server.home;
		const git = (...args: string[]) => execFileSync("git", args, { cwd, encoding: "utf8" }).trim();
		if (!isolated) mkdirSync(join(cwd, ".git"));
		if (isolated) {
			mkdirSync(cwd);
			git("init", "-q", "-b", "main");
			git("config", "user.name", "Test");
			git("config", "user.email", "test@example.invalid");
			git("config", "commit.gpgsign", "false");
			git("commit", "-qm", "Seed", "--allow-empty");
		}
		const commands = [
			"printf 481 > alpha.txt && git add alpha.txt && git commit -qm alpha && git rev-parse HEAD",
			"printf 133 > beta.txt && git add beta.txt && git commit -qm beta && git rev-parse HEAD",
		];
		const plugins = ["swarm", "subagents", "prompt", "environments", "mentions", ...(isolated ? ["tools"] : [])].map(
			(name) => fileURLToPath(new URL(`../../${name}/`, import.meta.url)),
		);
		const h = await testHarness(
			server,
			{ plugins, location: { machine, folder: ids.folder(cwd) }, settings: "agent thing" },
			ctx,
		);
		t.after(async () => {
			try {
				await h.close(ctx);
			} finally {
				await server.close(ctx);
			}
		});
		let requests = 0;
		const step: FauxResponseFactory = async (req, opts) => {
			const sanitized = JSON.stringify(req)
				.replaceAll(server.home, "/sandbox")
				.replaceAll(process.env.HOME!, "/home/test");
			const data: typeof req = JSON.parse(sanitized);
			if (!requests) assert.match(sanitized, /You coordinate an AmazMe swarm/);
			requests++;
			const result = await provider
				.streamSimple(model, data, { apiKey, maxTokens: 1800, ...(opts?.signal ? { signal: opts.signal } : {}) })
				.result();
			if (result.stopReason === "error") t.diagnostic("DeepSeek provider request failed");
			assert.notEqual(result.stopReason, "error", result.errorMessage);
			for (const part of result.content)
				if (part.type === "toolCall") {
					if (part.name === "bash")
						assert.ok(
							isolated && commands.includes(String(part.arguments.command)),
							"Only the exact fixture commands are allowed",
						);
					else {
						assert.equal(part.name, "codemode");
						const code = String(part.arguments.code);
						// A worker may verify arithmetic in the sandbox or look up a tool signature.
						// Only allow access to the four Swarm tools. The test still requires the actual board effects.
						if (isolated)
							assert.match(
								code,
								/(?:\bapi|tools\.pi__subagents__tools__(swarm|swarm_wait|post_message|read_board))\s*\(/,
							);
						assert.doesNotMatch(
							code,
							/\btools\b(?!\.pi__subagents__tools__(swarm|swarm_wait|post_message|read_board)\s*\()/,
							"Only Swarm tools are allowed in the fixture",
						);
					}
				}
			return result;
		};
		const handoff = !isolated && process.env.AMAZME_SWARM_HANDOFF === "1";
		// Handoffs can spend a second full turn on verification before the coordinator closes the board.
		const limit = isolated ? 30 : handoff ? 20 : 18;
		h.respond(Array.from({ length: limit }, () => step));
		const { person } = await owner(server, ctx);
		const harness = await h.harness(ctx);
		const text = isolated
			? `/swarm 在此临时仓库用两个独立 Git worktree，分别派 alpha 和 beta 作为作者。只允许各自用 bash 原样执行指定的单条命令，不要 cd，不读其他文件，命令最后会输出完整提交号，无需再运行其它命令。alpha 的命令是 \`${commands[0]}\`，beta 的命令是 \`${commands[1]}\`。协调者禁止调用 bash（包括通过 codemode），第一步直接 return await tools.pi__subagents__tools__swarm({action:"start",...})，后续都用 tools.pi__subagents__tools__ 前缀直接调用 swarm 系列工具，不要用别名。核对两位成员各自 inspect 的文件和提交，依次合入到当前分支，finish 清理，最后把文件中两个数字的和写入结束摘要和最终答复。不推送。`
			: handoff
				? "/swarm 请启动两个成员 alpha 和 beta。alpha 独立算出 37×13，beta 独立算出 19×7。收到两份结果后，协调者必须用 post_message 在共享板上单独 @beta 让它额外复核两数之和，等它再次答复。仅做心算，不操作文件。全部使用 tools.pi__subagents__tools__ 前缀直接调用工具，不使用别名。复核后调用 swarm 的 overview 动作，把本轮概览调整成紧凑模式，先显示结果、再显示进度，仅这两个区块。最后协调者把总和写入看板结束摘要和最终答复。"
				: "/swarm 请启动两个成员 alpha 和 beta。alpha 独立算出 37×13，beta 独立算出 19×7。仅做心算，不要操作任何文件。收到两份结果后协调者计算两数之和，把总和写入看板结束摘要和最终答复。";
		await h.host.root(async (context) => {
			const expansion = await context.get(Expansion, {});
			await harness.submit(
				undefined,
				{
					text,
					requestId: uuidv7(),
					author: { kind: "person", person, name: "Tester" },
					mentions: (deadline, c) =>
						expansion.expand({ conversation: ROOT_CONVERSATION, text, mentions: [], deadline }, c),
				},
				context,
			);
		}, ctx);
		for (let i = 0; i < 150; i++) {
			await harness.durable.waitForIdle(ctx);
			const board = (await harness.durable.snapshot(SwarmDoc, ctx))?.current;
			if (board?.phase === "finished") {
				assert.equal(board.members.length, 2);
				if (isolated) {
					assert.equal(board.worktrees?.length, 2);
					for (const tree of board.worktrees!) {
						assert.equal(tree.state, "removed");
						assert.equal(existsSync(tree.path), false);
						assert.ok(tree.head);
						git("merge-base", "--is-ancestor", tree.head, "HEAD");
					}
					assert.equal(git("branch", "--format=%(refname:short)"), "main");
					assert.equal(git("worktree", "list", "--porcelain").match(/^worktree /gm)?.length, 1);
					assert.equal(readFileSync(join(cwd, "alpha.txt"), "utf8"), "481");
					assert.equal(readFileSync(join(cwd, "beta.txt"), "utf8"), "133");
					assert.equal(git("status", "--porcelain"), "");
				}
				if (handoff) {
					assert.deepEqual(board.layout?.sections, ["summary", "progress"]);
					assert.equal(board.layout?.compact, true);
					const followup = board.posts.find(
						(p) => p.kind === "message" && p.agent === "coordinator" && p.targets.includes("beta"),
					);
					assert.ok(followup);
					assert.deepEqual(followup.targets, ["beta"]);
					assert.ok(
						board.posts.some(
							(p) => p.kind === "result" && p.agent === "beta" && p.seq > followup.seq && p.text.includes("614"),
						),
					);
				}
				assert.ok(board.members.every((m) => m.state === "done"));
				assert.match(board.posts.at(-1)!.text, /614/);
				assert.match(board.highlights?.result ?? "", /614/);
				assert.ok(board.highlights?.sources.length);
				assert.ok(!h.results().some((r) => r.text.includes("Cannot use a settled overlay")));
				const root = await harness.durable.root(ctx);
				const transcript = (await root.entries({ order: "ascending" }, 100, undefined, ctx)).items;
				const closed = transcript.findLastIndex((entry) => entry.kind === SwarmLink.kind);
				assert.ok(closed >= 0);
				const link = transcript[closed]!.data;
				assert.ok(link && typeof link === "object" && "id" in link && "brief" in link && link.brief);
				assert.equal(link.id, board.id);
				assert.ok(!("pending" in link));
				const reply = transcript
					.slice(closed + 1)
					.flatMap((entry) => entry.model ?? [])
					.findLast((m) => m.role === "assistant");
				assert.equal(reply?.stopReason, "stop");
				assert.match(JSON.stringify(reply.content), /614/);
				assert.deepEqual(h.errors, []);
				t.diagnostic(`${requests} DeepSeek requests, ${board.posts.length} board posts, final answer verified`);
				return;
			}
			if (!board || requests >= limit || board.members.some((m) => m.state === "failed")) {
				break;
			}
			await new Promise((resolve) => setTimeout(resolve, 500));
		}
		const last = (await harness.durable.snapshot(SwarmDoc, ctx))?.current;
		assert.fail(
			`Did not finish after ${requests} model requests (limit ${limit}). Phase ${last?.phase}, states ${last?.members.map((m) => m.state)}, posts ${last?.posts.map((p) => p.kind)}, failed tools ${h.results().filter((r) => r.isError).length}`,
		);
	},
);
