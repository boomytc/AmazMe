import assert from "node:assert/strict";
import { existsSync, readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { dirname, join } from "node:path";
import { describe, test } from "node:test";
import { fileURLToPath } from "node:url";
import vm from "node:vm";
import {
	attentionOnPendingApprovals,
	shouldFlashFrame,
	shouldNotifyApprovals,
} from "../dist/attention.js";
import { DesktopApiError, PythonDesktopApi } from "../dist/desktop-api.js";
import { desktopLocale, parseDesktopLocale } from "../dist/locale.js";
import { desktopBuildOutputs, desktopRequiredOutputs } from "../../../scripts/dev-desktop.mjs";

const __dirname = dirname(fileURLToPath(import.meta.url));
const GUI_ROOT = dirname(__dirname);

describe("@amazme/gui 核心不变量回归测试", () => {
	test("主进程持久化存储分区 persist:amazme、安全隔离配置与零标题/聚焦轮询退化", () => {
		const mainSource = readFileSync(join(GUI_ROOT, "src", "main.ts"), "utf8");
		assert.match(mainSource, /STORAGE_PARTITION\s*=\s*"persist:amazme"/);
		assert.match(mainSource, /partition:\s*STORAGE_PARTITION/);
		assert.match(mainSource, /contextIsolation:\s*true/);
		assert.match(mainSource, /nodeIntegration:\s*false/);
		assert.match(mainSource, /sandbox:\s*true/);
		assert.match(mainSource, /webSecurity:\s*true/);

		// 彻底告别旧 title.ts 与 page-title-updated "(n) " 正则解析
		assert.equal(existsSync(join(GUI_ROOT, "src", "title.ts")), false);
		assert.equal(mainSource.includes("page-title-updated"), false);
		assert.equal(mainSource.includes("readDesktopDocumentLanguage"), false);

		// 通过白名单 IPC 接收审批数与语言变更
		assert.match(mainSource, /ipcMain\.on\("amazme:set-pending-approvals"/);
		assert.match(mainSource, /ipcMain\.on\("amazme:set-locale"/);

		// focus 事件仅停止闪烁，绝不触发 HTTP localePreference() 或 executeJavaScript 轮询
		const focusBlock = mainSource.match(/created\.on\("focus",\s*\(\)\s*=>\s*\{[\s\S]*?\}\);/);
		assert.ok(focusBlock, "应存在 window focus 监听");
		assert.equal(focusBlock[0].includes("localePreference"), false);
		assert.equal(focusBlock[0].includes("executeJavaScript"), false);

		// localePreference() 仅在启动 boot() 时调用一次
		const localePrefCalls = mainSource.match(/desktopApi\.localePreference\(/g) ?? [];
		assert.equal(localePrefCalls.length, 1);
	});

	test("IPC 审批计数与注意状态转换（无标题正则）及 preload.cjs 白名单校验", () => {
		// 0 -> 1 未聚焦可见：闪烁但不弹通知
		assert.deepEqual(attentionOnPendingApprovals(0, 1, false, true), {
			pending: 1,
			flash: true,
			notify: false,
		});
		// 1 -> 2 未聚焦可见：不重复触发闪烁
		assert.deepEqual(attentionOnPendingApprovals(1, 2, false, true), {
			pending: 2,
			flash: undefined,
			notify: false,
		});
		// 0 -> 1 已聚焦可见：既不闪烁也不通知
		assert.deepEqual(attentionOnPendingApprovals(0, 1, true, true), {
			pending: 1,
			flash: undefined,
			notify: false,
		});
		// 0 -> 1 隐藏窗口：闪烁并触发系统通知
		assert.deepEqual(attentionOnPendingApprovals(0, 1, false, false), {
			pending: 1,
			flash: true,
			notify: true,
		});
		// 1 -> 2 隐藏窗口：上升时再次通知
		assert.deepEqual(attentionOnPendingApprovals(1, 2, false, false), {
			pending: 2,
			flash: undefined,
			notify: true,
		});
		// 2 -> 0 归零：立即停止闪烁
		assert.deepEqual(attentionOnPendingApprovals(2, 0, false, true), {
			pending: 0,
			flash: false,
			notify: false,
		});
		// 非法负数/小数归一化为 0
		assert.deepEqual(attentionOnPendingApprovals(1, -3, false, true), {
			pending: 0,
			flash: false,
			notify: false,
		});
		assert.equal(shouldFlashFrame(0, 1, false), true);
		assert.equal(shouldFlashFrame(0, 1, true), false);
		assert.equal(shouldNotifyApprovals(0, 1, false), true);
		assert.equal(shouldNotifyApprovals(1, 1, false), false);

		// 沙箱执行 preload.cjs，验证暴露窄方法与 IPC 通道参数校验
		const preloadSource = readFileSync(join(GUI_ROOT, "src", "preload.cjs"), "utf8");
		const sent = [];
		let exposedName = "";
		let exposedApi;
		const fakeElectron = {
			contextBridge: {
				exposeInMainWorld(name, api) {
					exposedName = name;
					exposedApi = api;
				},
			},
			ipcRenderer: {
				invoke: async () => [],
				on: () => {},
				removeListener: () => {},
				send(channel, payload) {
					sent.push([channel, payload]);
				},
			},
		};
		const localRequire = createRequire(join(GUI_ROOT, "src", "preload.cjs"));
		const customRequire = (id) => (id === "electron" ? fakeElectron : localRequire(id));
		vm.runInNewContext(preloadSource, {
			require: customRequire,
			process: { platform: "darwin" },
			module: { exports: {} },
			exports: {},
		});

		assert.equal(exposedName, "amazmeDesktop");
		assert.ok(exposedApi);
		exposedApi.setPendingApprovals(2);
		exposedApi.setPendingApprovals(-1);
		exposedApi.setPendingApprovals(1.2);
		exposedApi.setLocale("en");
		exposedApi.setLocale("");
		exposedApi.setLocale("x".repeat(40));
		exposedApi.setWindowBackground("#123456");

		assert.deepEqual(sent, [
			["amazme:set-pending-approvals", 2],
			["amazme:set-locale", "en"],
			["amazme:set-window-background", "#123456"],
		]);
	});

	test("缓存 locale 解析与优先级（renderer 上报优先，回退保存偏好与系统语言）", () => {
		assert.equal(parseDesktopLocale("zh"), "zh");
		assert.equal(parseDesktopLocale("zh-Hans"), "zh");
		assert.equal(parseDesktopLocale("en"), "en");
		assert.equal(parseDesktopLocale(" en-US "), "en");
		assert.equal(parseDesktopLocale("fr-FR"), undefined);
		assert.equal(parseDesktopLocale(""), undefined);
		assert.equal(parseDesktopLocale("en-" + "x".repeat(40)), undefined);
		assert.equal(parseDesktopLocale(123), undefined);

		assert.equal(desktopLocale("zh", ["zh-CN"], "en-US"), "en");
		assert.equal(desktopLocale("zh", ["en-US"], undefined), "zh");
		assert.equal(desktopLocale("auto", ["zh-CN"], "invalid-lang"), "zh");
		assert.equal(desktopLocale(undefined, ["en-GB"], undefined), "en");
	});

	test("DesktopApiError 结构化校验：就绪、超时、网络、非 2xx、非 JSON、非法字段与保存确认", async () => {
		const ready = { origin: "http://127.0.0.1:43210", hostEpoch: 7, profileId: "p1" };

		// 1. 后端未就绪
		const unreadyApi = new PythonDesktopApi(() => undefined, () => "", () => "", async () => {
			throw new Error("should not fetch");
		});
		await assert.rejects(
			() => unreadyApi.readPreferences(),
			(err) =>
				err instanceof DesktopApiError &&
				err.code === "backend_not_ready" &&
				err.endpoint === "/api/v1/settings",
		);

		// 2. 超时与网络故障区分
		const timeoutApi = new PythonDesktopApi(
			() => ready,
			() => "/tmp/profile",
			() => "tok",
			async () => {
				const e = new Error("timed out");
				e.name = "TimeoutError";
				throw e;
			},
		);
		await assert.rejects(
			() => timeoutApi.readPreferences(),
			(err) => err instanceof DesktopApiError && err.code === "request_timeout",
		);

		const networkApi = new PythonDesktopApi(
			() => ready,
			() => "/tmp/profile",
			() => "tok",
			async () => {
				throw new TypeError("fetch failed");
			},
		);
		await assert.rejects(
			() => networkApi.readPreferences(),
			(err) => err instanceof DesktopApiError && err.code === "network_error",
		);

		// 3. 非 2xx 提取结构化 status 与 code
		const httpErrApi = new PythonDesktopApi(
			() => ready,
			() => "/tmp/profile",
			() => "tok",
			async () =>
				new Response(JSON.stringify({ code: "stale_client_binding" }), {
					status: 409,
					headers: { "content-type": "application/json" },
				}),
		);
		await assert.rejects(
			() => httpErrApi.readPreferences(),
			(err) =>
				err instanceof DesktopApiError &&
				err.status === 409 &&
				err.code === "stale_client_binding",
		);

		// 4. 非 JSON content-type
		const htmlApi = new PythonDesktopApi(
			() => ready,
			() => "/tmp/profile",
			() => "tok",
			async () =>
				new Response("<html>error</html>", {
					status: 200,
					headers: { "content-type": "text/html" },
				}),
		);
		await assert.rejects(
			() => htmlApi.readPreferences(),
			(err) => err instanceof DesktopApiError && err.code === "invalid_content_type",
		);

		// 5. 非法 JSON 负载
		const badJsonApi = new PythonDesktopApi(
			() => ready,
			() => "/tmp/profile",
			() => "tok",
			async () =>
				new Response("{bad json", {
					status: 200,
					headers: { "content-type": "application/json" },
				}),
		);
		await assert.rejects(
			() => badJsonApi.readPreferences(),
			(err) => err instanceof DesktopApiError && err.code === "invalid_json",
		);

		// 6. 非法 preferences 与 revision 字段校验
		const badPrefsApi = new PythonDesktopApi(
			() => ready,
			() => "/tmp/profile",
			() => "tok",
			async () =>
				new Response(
					JSON.stringify({ revision: 1, preferences: { closeWindow: "destroy" } }),
					{ status: 200, headers: { "content-type": "application/json" } },
				),
		);
		await assert.rejects(
			() => badPrefsApi.readPreferences(),
			(err) => err instanceof DesktopApiError && err.code === "invalid_preferences",
		);

		const badRevApi = new PythonDesktopApi(
			() => ready,
			() => "/tmp/profile",
			() => "tok",
			async () =>
				new Response(JSON.stringify({ revision: -1, preferences: {} }), {
					status: 200,
					headers: { "content-type": "application/json" },
				}),
		);
		await assert.rejects(
			() => badRevApi.readPreferences(),
			(err) => err instanceof DesktopApiError && err.code === "invalid_revision",
		);

		// 7. 正常读取与保存往返 + 服务端回显不匹配检测
		let savedBody;
		const roundTripApi = new PythonDesktopApi(
			() => ready,
			() => "/tmp/profile",
			() => "tok",
			async (url, init) => {
				if (String(url).endsWith("/api/v1/settings")) {
					return new Response(
						JSON.stringify({
							revision: 3,
							preferences: {
								locale: "en",
								closeWindow: "background",
								closeWindowPrompt: true,
								idleQuit: false,
							},
						}),
						{ status: 200, headers: { "content-type": "application/json" } },
					);
				}
				savedBody = JSON.parse(String(init?.body ?? "{}"));
				return new Response(
					JSON.stringify({ revision: 4, preferences: savedBody.preferences }),
					{ status: 200, headers: { "content-type": "application/json" } },
				);
			},
		);

		assert.equal(await roundTripApi.localePreference(), "en");
		await roundTripApi.savePreferences({
			closeWindow: "quit",
			closeWindowPrompt: false,
			idleQuit: true,
		});
		assert.equal(savedBody.expected_revision, 3);
		assert.equal(savedBody.preferences.closeWindow, "quit");
		assert.equal(savedBody.preferences.locale, "en");

		const mismatchApi = new PythonDesktopApi(
			() => ready,
			() => "/tmp/profile",
			() => "tok",
			async (url) => {
				if (String(url).endsWith("/api/v1/settings")) {
					return new Response(JSON.stringify({ revision: 1, preferences: {} }), {
						status: 200,
						headers: { "content-type": "application/json" },
					});
				}
				return new Response(
					JSON.stringify({
						revision: 2,
						preferences: { closeWindow: "background", closeWindowPrompt: true, idleQuit: false },
					}),
					{ status: 200, headers: { "content-type": "application/json" } },
				);
			},
		);
		await assert.rejects(
			() =>
				mismatchApi.savePreferences({
					closeWindow: "quit",
					closeWindowPrompt: false,
					idleQuit: true,
				}),
			(err) => err instanceof DesktopApiError && err.code === "preferences_mismatch",
		);
	});

	test("dev-desktop 构建指纹与必需产物包含 packages/web/dist 的共享模块导出", () => {
		const repoRoot = dirname(dirname(GUI_ROOT));
		const required = desktopRequiredOutputs(repoRoot).map((item) => item.replaceAll("\\", "/"));
		const outputs = desktopBuildOutputs(repoRoot).map((item) => item.replaceAll("\\", "/"));
		for (const file of ["assets.js", "locale.js", "strings.js", "errors.js"]) {
			assert.ok(
				required.some((entry) => entry.endsWith(`/packages/web/dist/${file}`)),
				`desktopRequiredOutputs 缺少 packages/web/dist/${file}`,
			);
		}
		assert.ok(
			outputs.some((entry) => entry.endsWith("/packages/web/dist")),
			"desktopBuildOutputs 必须覆盖整个 packages/web/dist 目录",
		);
	});
});
