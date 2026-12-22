import assert from "node:assert/strict";
import { describe, test } from "node:test";
import { transcriptBlocks } from "../dist/app/view.js";
import {
	desktopBridge,
	setDesktopLocale,
	setPendingApprovals,
	setWindowBackground,
} from "../dist/desktop.js";
import {
	apiErrorMessageCopy,
	errorCodeCopy,
	errorMessageCopy,
	toolDiagnosticCopy,
} from "../dist/errors.js";
import {
	comboboxDisplayValue,
	INITIAL_COMBOBOX_STATE,
	reduceComboboxState,
	shouldIgnoreComboboxKey,
} from "../dist/react/combobox.js";
import { Presentation } from "../dist/react/state.js";
import { EN, translate } from "../dist/strings.js";
import { ApiContractError, parseContract } from "../dist/transport/api.js";
import { applyFrame, requestStatusCopy } from "../dist/transport/stream.js";
import { failureView, windowTitle } from "../dist/view.js";

const CJK_RE = /[\u4e00-\u9fff]/u;

describe("@amazme/web 核心不变量回归测试", () => {
	test("ComposerView 状态切片对 connecting 与 promptHistory 变化精确通知，且不受无关字段干扰", () => {
		const presentation = new Presentation({ name: "AmazMe" });
		let composerNotifies = 0;
		const unsubscribe = presentation.composer.subscribe(() => {
			composerNotifies += 1;
		});
		try {
			const base = {
				...failureView("en", ""),
				connecting: false,
				promptHistory: ["first prompt"],
			};
			presentation.render(base);
			assert.equal(composerNotifies, 1);

			// 相同内容重复 render 不应触发冗余通知
			presentation.render({ ...base });
			assert.equal(composerNotifies, 1);

			// 修改 connecting 必须通知 ComposerView 切片
			const connectingView = { ...base, connecting: true };
			presentation.render(connectingView);
			assert.equal(composerNotifies, 2);
			assert.equal(presentation.composer.getSnapshot()?.connecting, true);

			// 修改 promptHistory 必须通知 ComposerView 切片
			const historyView = {
				...connectingView,
				promptHistory: ["first prompt", "second prompt"],
			};
			presentation.render(historyView);
			assert.equal(composerNotifies, 3);
			assert.deepEqual(presentation.composer.getSnapshot()?.promptHistory, [
				"first prompt",
				"second prompt",
			]);

			// 修改与 ComposerView 无关的字段（rosterFilter）不应触发 composer 通知
			presentation.render({ ...historyView, rosterFilter: "filter-query" });
			assert.equal(composerNotifies, 3);
		} finally {
			unsubscribe();
			presentation.dispose();
		}
	});

	test("applyFrame 结构共享：未修改分支保持引用一致，修改分支不可变更新", () => {
		const binding = {
			attachment_id: "att-1",
			session_id: "sess-1",
			host_epoch: 1,
		};
		const initialSnapshot = {
			session_id: "sess-1",
			stream_id: "stream-1",
			seq: "1",
			state: "ready",
			requests: [
				{
					request_id: "req-1",
					run_id: "req-1",
					parent_id: "",
					kind: "root",
					text: "hello",
					status: "running",
					generation: 1,
					accepted_revision: "1",
					revision: "1",
				},
			],
			events: [],
			approvals: [
				{
					approval_id: "appr-1",
					request_id: "req-1",
					state: "pending",
					revision: "1",
					proposal_digest: "d1",
					call: { id: "c1", name: "shell", arguments: "{}" },
				},
			],
			effects: [
				{
					call_id: "call-1",
					session_id: "sess-1",
					request_id: "req-1",
					reason: "tool_outcome_unknown",
					resource_clean: false,
					reconciled: false,
				},
			],
			previews: [],
			questions: [],
			pending: 1,
			next_wake_ms: 0,
		};

		const snap1 = applyFrame(
			undefined,
			{
				binding_id: binding.attachment_id,
				stream_id: "stream-1",
				snapshot: initialSnapshot,
			},
			binding,
		);

		// 1. 仅更新 preview：未触碰分支（requests/approvals/effects/questions/events）严格复用原引用
		const snap2 = applyFrame(
			snap1,
			{
				binding_id: binding.attachment_id,
				stream_id: "stream-1",
				batches: [
					{
						stream_id: "stream-1",
						seq: "2",
						revision: "2",
						base_revision: "1",
						events: [
							{
								seq: "2",
								kind: "preview",
								request_id: "req-1",
								text: "",
								preview: {
									request_id: "req-1",
									run_id: "req-1",
									generation: 1,
									preview_seq: "1",
									text: "streaming...",
								},
							},
						],
					},
				],
			},
			binding,
		);

		assert.equal(snap2.requests, snap1.requests);
		assert.equal(snap2.approvals, snap1.approvals);
		assert.equal(snap2.effects, snap1.effects);
		assert.equal(snap2.questions, snap1.questions);
		assert.equal(snap2.events, snap1.events);
		assert.notEqual(snap2.previews, snap1.previews);
		assert.equal(snap1.previews?.length, 0);
		assert.equal(snap2.previews?.length, 1);
		assert.equal(snap2.previews?.[0]?.text, "streaming...");

		// 2. cleanup 更新 effect.resource_clean：不可变替换 effects，不篡改旧快照，其余未改分支保引用
		const snap3 = applyFrame(
			snap2,
			{
				binding_id: binding.attachment_id,
				stream_id: "stream-1",
				batches: [
					{
						stream_id: "stream-1",
						seq: "3",
						revision: "3",
						base_revision: "2",
						events: [
							{
								seq: "3",
								kind: "cleanup",
								request_id: "req-1",
								text: JSON.stringify({
									state: "clean",
									proof_id: "proof-1",
									session_id: "sess-1",
								}),
							},
						],
					},
				],
			},
			binding,
		);

		assert.equal(snap3.requests, snap2.requests);
		assert.equal(snap3.approvals, snap2.approvals);
		assert.equal(snap3.previews, snap2.previews);
		assert.notEqual(snap3.effects, snap2.effects);
		assert.equal(snap2.effects?.[0]?.resource_clean, false);
		assert.equal(snap3.effects?.[0]?.resource_clean, true);
	});

	test("预编译 schema 正则校验在热路径零重复 new RegExp 且准确拦截非法字段", () => {
		const validFeedback = {
			operation_id: "0123456789abcdef0123456789abcdef",
			session_id: "abcdef0123456789abcdef0123456789",
			request_id: "req_1.2-3",
			rating: "up",
			revision: 1,
		};
		const invalidFeedback = {
			...validFeedback,
			operation_id: "NOT_A_VALID_32_HEX_ID",
		};

		const OriginalRegExp = globalThis.RegExp;
		let constructed = 0;
		const SpyRegExp = new Proxy(OriginalRegExp, {
			construct(target, args, newTarget) {
				constructed += 1;
				return Reflect.construct(target, args, newTarget);
			},
		});
		globalThis.RegExp = SpyRegExp;
		try {
			const parsed = parseContract("AnswerFeedback", validFeedback);
			assert.equal(parsed.operation_id, validFeedback.operation_id);
			assert.throws(
				() => parseContract("AnswerFeedback", invalidFeedback),
				ApiContractError,
			);
			assert.equal(constructed, 0, "校验热路径不应重复构造 RegExp");
		} finally {
			globalThis.RegExp = OriginalRegExp;
		}
	});

	test("windowTitle 无 (n) 前缀 hack，Desktop Bridge 在浏览器安全 no-op 并在桌面壳校验透传", () => {
		assert.equal(
			windowTitle({ appName: "AmazMe", sessionName: undefined }),
			"AmazMe",
		);
		assert.equal(
			windowTitle({ appName: "AmazMe", sessionName: "Design Review" }),
			"Design Review — AmazMe",
		);
		// 会话名自带 (2) 不应被篡改或转义全角括号
		assert.equal(
			windowTitle({ appName: "AmazMe", sessionName: "(2) Sprint" }),
			"(2) Sprint — AmazMe",
		);

		const previous = globalThis.amazmeDesktop;
		try {
			// 纯浏览器模式（无 bridge）安全 no-op
			delete globalThis.amazmeDesktop;
			assert.equal(desktopBridge(), undefined);
			assert.doesNotThrow(() => {
				setPendingApprovals(3);
				setDesktopLocale("en");
				setWindowBackground("#112233");
			});

			// 桌面壳模式：合法调用透传，非法输入被过滤
			const calls = [];
			globalThis.amazmeDesktop = {
				platform: "darwin",
				pickDirectories: async () => [],
				setPendingApprovals: (count) => calls.push(["approvals", count]),
				setLocale: (locale) => calls.push(["locale", locale]),
				setWindowBackground: (color) => calls.push(["bg", color]),
			};

			assert.equal(desktopBridge()?.platform, "darwin");
			setPendingApprovals(0);
			setPendingApprovals(4);
			setPendingApprovals(-1);
			setPendingApprovals(1.5);
			setDesktopLocale("en");
			setDesktopLocale("zh-Hans");
			setDesktopLocale("");
			setDesktopLocale("a".repeat(33));
			setWindowBackground("#aabbcc");
			setWindowBackground("not-a-color");

			assert.deepEqual(calls, [
				["approvals", 0],
				["approvals", 4],
				["locale", "en"],
				["locale", "zh-Hans"],
				["bg", "#aabbcc"],
			]);
		} finally {
			if (previous === undefined) delete globalThis.amazmeDesktop;
			else globalThis.amazmeDesktop = previous;
		}
	});

	test("英文模式核心文案字典、请求状态与错误映射零硬编码中文穿透", () => {
		for (const [key, value] of Object.entries(EN)) {
			assert.equal(
				CJK_RE.test(value),
				false,
				`英文文案键 ${key} 包含硬编码中文: ${value}`,
			);
			const rendered = translate("en", key, {
				count: "2",
				name: "demo",
				path: "a.txt",
				reason: "failed",
				seconds: "5",
				providers: "openai",
				time: "12:00",
				session: "s1",
				at: "12:00",
				zone: "UTC",
				expression: "0 9 * * *",
				age: "2m",
				type: "object",
				operation: "POST /api/v1/sessions",
				key: "session_id",
				code: "1",
				lines: "10",
				bytes: "128",
				first: "1",
				last: "10",
				total: "20",
				limit: "",
				next: "11",
			});
			assert.equal(
				CJK_RE.test(rendered),
				false,
				`translate("en", "${key}") 输出包含中文: ${rendered}`,
			);
		}

		const statuses = [
			"queued",
			"running",
			"waiting_approval",
			"waiting_input",
			"waiting_children",
			"waiting_time",
			"waiting_host",
			"cancelling",
			"cleaning",
			"blocked",
			"succeeded",
			"cancelled",
			"interrupted",
			"failed",
			"unknown",
		];
		for (const status of statuses) {
			const copy = requestStatusCopy("en", status);
			assert.ok(copy.length > 0);
			assert.equal(CJK_RE.test(copy), false, `status=${status} 泄漏中文: ${copy}`);
		}

		const codes = [
			"not_found",
			"permission_denied",
			"rate_limit_exceeded",
			"context_length_exceeded",
			"worker_blocked",
			"stale_client_binding",
			"connect_backend_first",
			"stream_gap",
			"write_body_mismatch",
			"terminal_queue_full",
		];
		for (const code of codes) {
			const copy = errorCodeCopy("en", code);
			assert.ok(copy && copy.length > 0, `缺失错误码映射: ${code}`);
			assert.equal(CJK_RE.test(copy), false, `errorCodeCopy("en", "${code}") 泄漏中文: ${copy}`);
		}

		const messages = [
			"Failed to fetch",
			"No model is configured",
			"contract_response_invalid:Snapshot",
			"Command timed out after 30 seconds",
			"worker_custom_transient_error",
			"Could not edit file: src/a.ts. Error code: permission_denied.",
		];
		for (const message of messages) {
			const copy = errorMessageCopy("en", message);
			assert.ok(copy.length > 0);
			assert.equal(CJK_RE.test(copy), false, `errorMessageCopy 泄漏中文: ${copy}`);
		}

		const apiCopy = apiErrorMessageCopy("en", "execution_blocked", "storage_failure");
		assert.equal(CJK_RE.test(apiCopy), false);

		const diagCopy = toolDiagnosticCopy("en", "exit_code", "Command exited with code 2");
		assert.equal(CJK_RE.test(diagCopy), false);
		assert.ok(diagCopy.includes("2"));
	});

	test("transcriptBlocks 缓存键包含 hasFeedbackForSession，异步到达 answerFeedback 时精确失效重建", () => {
		const receipt = {
			request_id: "req-fb-1",
			run_id: "req-fb-1",
			parent_id: "",
			kind: "root",
			text: "hello",
			answer: "final answer",
			status: "succeeded",
			generation: 1,
			accepted_revision: "1",
			revision: "2",
		};
		const snapshot = {
			session_id: "sess-fb-1",
			stream_id: "stream-fb-1",
			seq: "2",
			state: "ready",
			requests: [receipt],
			events: [],
			approvals: [],
			effects: [],
			previews: [],
			questions: [],
			pending: 0,
			next_wake_ms: 0,
		};

		// 1. answerFeedback 尚未到达时：无 feedback 控件
		const before = transcriptBlocks("en", snapshot, undefined);
		const assistantBefore = before.find((block) => block.kind === "assistant");
		assert.ok(assistantBefore);
		assert.equal(assistantBefore.feedback, undefined);

		// 2. 同一 Receipt 引用下异步到达空 records 的 answerFeedback（仅 hasFeedbackForSession 变为 true）：缓存必须失效并生成 feedback 控件
		const after = transcriptBlocks("en", snapshot, {
			session_id: "sess-fb-1",
			records: [],
		});
		const assistantAfter = after.find((block) => block.kind === "assistant");
		assert.ok(assistantAfter);
		assert.ok(assistantAfter.feedback, "异步 answerFeedback 到达后必须重建带 feedback 控件的块");
		assert.equal(assistantAfter.feedback.rating, null);

		// 3. 切到其它 session 的 feedback 时回退为无控件
		const other = transcriptBlocks("en", snapshot, {
			session_id: "sess-other",
			records: [],
		});
		const assistantOther = other.find((block) => block.kind === "assistant");
		assert.equal(assistantOther?.feedback, undefined);
	});

	test("ComboboxField 状态机：输入过滤不清空原值、Escape/外部点击恢复原标签、选中后程序化聚焦不重开且守卫 IME", () => {
		const options = [
			{ value: "openai:gpt-5", label: "GPT-5" },
			{ value: "anthropic:claude-4", label: "Claude 4" },
		];
		const selectedValue = "openai:gpt-5";

		// 1. 聚焦打开并输入过滤词，仅更新本地 query，不清空原 selectedValue；Escape/close 恢复原标签
		let state = reduceComboboxState(INITIAL_COMBOBOX_STATE, {
			type: "focus",
			disabled: false,
			selectedIndex: 0,
		});
		assert.equal(state.open, true);
		state = reduceComboboxState(state, { type: "query", value: "clau" });
		assert.equal(comboboxDisplayValue(options, selectedValue, state.query), "clau");
		state = reduceComboboxState(state, { type: "close" });
		assert.equal(state.open, false);
		assert.equal(state.query, null);
		assert.equal(comboboxDisplayValue(options, selectedValue, state.query), "GPT-5");

		// 2. 选中后程序化 focus 不重新打开下拉框，下一次真实用户 focus 才重新打开
		state = reduceComboboxState(state, { type: "select", suppressFocusOpen: true });
		assert.equal(state.open, false);
		assert.equal(state.suppressNextFocusOpen, true);
		state = reduceComboboxState(state, { type: "focus", disabled: false, selectedIndex: 1 });
		assert.equal(state.open, false);
		assert.equal(state.suppressNextFocusOpen, false);
		state = reduceComboboxState(state, { type: "focus", disabled: false, selectedIndex: 1 });
		assert.equal(state.open, true);

		// 3. IME 组合输入守卫
		assert.equal(shouldIgnoreComboboxKey({ key: "Enter", isComposing: true }), true);
		assert.equal(shouldIgnoreComboboxKey({ key: "Process", isComposing: false }), true);
		assert.equal(shouldIgnoreComboboxKey({ key: "Enter", isComposing: false }), false);
	});
});
