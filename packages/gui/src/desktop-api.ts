import type { DesktopPreferences } from "./lifecycle.ts";
import { DEFAULT_DESKTOP_PREFERENCES } from "./lifecycle.ts";
import { readControlToken, type PythonReady } from "./python-backend.ts";

const REQUEST_TIMEOUT_MS = 15_000;
const MAX_ERROR_DETAIL_CHARS = 256;

export class DesktopApiError extends Error {
	readonly endpoint: string;
	readonly status: number | undefined;
	readonly code: string | undefined;

	constructor(message: string, options: { readonly endpoint: string; readonly status?: number; readonly code?: string; readonly cause?: unknown }) {
		super(message, options.cause === undefined ? undefined : { cause: options.cause });
		this.name = "DesktopApiError";
		this.endpoint = options.endpoint;
		this.status = options.status;
		this.code = options.code;
	}
}

interface SettingsSnapshot {
	readonly preferences: DesktopPreferences;
	readonly revision: number;
	readonly raw: Readonly<Record<string, unknown>>;
}

function record(value: unknown, endpoint: string): Record<string, unknown> {
	if (typeof value !== "object" || value === null || Array.isArray(value)) {
		throw new DesktopApiError("桌面后端返回了无效的 JSON 对象", { endpoint, code: "invalid_payload" });
	}
	return value as Record<string, unknown>;
}

function preferences(value: unknown, endpoint: string): DesktopPreferences {
	const raw = record(value, endpoint);
	if (raw.closeWindow !== undefined && raw.closeWindow !== "background" && raw.closeWindow !== "quit") {
		throw new DesktopApiError("桌面关闭偏好字段无效", { endpoint, code: "invalid_preferences" });
	}
	if (raw.closeWindowPrompt !== undefined && typeof raw.closeWindowPrompt !== "boolean") {
		throw new DesktopApiError("桌面关闭确认偏好字段无效", { endpoint, code: "invalid_preferences" });
	}
	if (raw.idleQuit !== undefined && typeof raw.idleQuit !== "boolean") {
		throw new DesktopApiError("桌面空闲退出偏好字段无效", { endpoint, code: "invalid_preferences" });
	}
	return {
		closeWindow: raw.closeWindow ?? DEFAULT_DESKTOP_PREFERENCES.closeWindow,
		closeWindowPrompt: raw.closeWindowPrompt ?? DEFAULT_DESKTOP_PREFERENCES.closeWindowPrompt,
		idleQuit: raw.idleQuit ?? DEFAULT_DESKTOP_PREFERENCES.idleQuit,
	};
}

function settings(value: unknown, endpoint: string): SettingsSnapshot {
	const root = record(value, endpoint);
	const revision = root.revision ?? 0;
	if (typeof revision !== "number" || !Number.isInteger(revision) || revision < 0) {
		throw new DesktopApiError("桌面设置版本号无效", { endpoint, code: "invalid_revision" });
	}
	const raw = root.preferences === undefined ? {} : record(root.preferences, endpoint);
	return { preferences: preferences(raw, endpoint), revision, raw };
}

function extractErrorCode(text: string): string | undefined {
	if (text.trim().length === 0) return undefined;
	try {
		const parsed: unknown = JSON.parse(text);
		if (typeof parsed !== "object" || parsed === null || Array.isArray(parsed)) return undefined;
		const body = parsed as Record<string, unknown>;
		for (const key of ["code", "detail", "message"] as const) {
			const candidate = body[key];
			if (typeof candidate === "string" && candidate.trim().length > 0) {
				return candidate.trim().slice(0, MAX_ERROR_DETAIL_CHARS);
			}
		}
	} catch {
		return undefined;
	}
	return undefined;
}

export class PythonDesktopApi {
	private readonly ready: () => PythonReady | undefined;
	private readonly profile: () => string;
	private readonly webToken: () => string;
	private readonly fetcher: typeof fetch;

	constructor(
		ready: () => PythonReady | undefined,
		profile: () => string,
		webToken: () => string,
		fetcher: typeof fetch = fetch,
	) {
		this.ready = ready;
		this.profile = profile;
		this.webToken = webToken;
		this.fetcher = fetcher;
	}

	private host(endpoint: string): PythonReady {
		const ready = this.ready();
		if (ready === undefined || this.profile().length === 0 || this.webToken().length === 0) {
			throw new DesktopApiError("桌面后端尚未就绪", { endpoint, code: "backend_not_ready" });
		}
		return ready;
	}

	private async requestJson(endpoint: string, init: RequestInit): Promise<unknown> {
		const ready = this.host(endpoint);
		let response: Response;
		try {
			response = await this.fetcher(`${ready.origin}${endpoint}`, {
				...init,
				redirect: "error",
				signal: AbortSignal.timeout(REQUEST_TIMEOUT_MS),
			});
		} catch (error: unknown) {
			const timedOut = error instanceof Error && (error.name === "TimeoutError" || error.name === "AbortError");
			throw new DesktopApiError(
				timedOut ? `桌面后端请求超时 (${endpoint})` : `桌面后端网络请求失败 (${endpoint})`,
				{ endpoint, code: timedOut ? "request_timeout" : "network_error", cause: error },
			);
		}
		if (!response.ok) {
			const bodyText = await response.text().catch(() => "");
			const detail = extractErrorCode(bodyText);
			throw new DesktopApiError(
				detail === undefined
					? `桌面后端请求失败 (${String(response.status)})`
					: `桌面后端请求失败 (${String(response.status)}): ${detail}`,
				{ endpoint, status: response.status, code: detail },
			);
		}
		const contentType = response.headers.get("content-type");
		if (contentType !== null && !contentType.toLowerCase().includes("application/json")) {
			await response.body?.cancel();
			throw new DesktopApiError(`桌面后端响应类型不是 JSON: ${contentType}`, {
				endpoint,
				status: response.status,
				code: "invalid_content_type",
			});
		}
		let text: string;
		try {
			text = await response.text();
		} catch (error: unknown) {
			throw new DesktopApiError(`读取桌面后端响应失败 (${endpoint})`, {
				endpoint,
				status: response.status,
				code: "read_failed",
				cause: error,
			});
		}
		try {
			return JSON.parse(text) as unknown;
		} catch (error: unknown) {
			throw new DesktopApiError(`桌面后端返回了非法 JSON (${endpoint})`, {
				endpoint,
				status: response.status,
				code: "invalid_json",
				cause: error,
			});
		}
	}

	async activity(): Promise<{ readonly active: boolean }> {
		const endpoint = "/control/desktop/activity";
		const value = record(
			await this.requestJson(endpoint, {
				headers: { Authorization: `Bearer ${readControlToken(this.profile())}` },
			}),
			endpoint,
		);
		if (typeof value.active !== "boolean") {
			throw new DesktopApiError("桌面活动状态响应无效", { endpoint, code: "invalid_activity" });
		}
		return { active: value.active };
	}

	async localePreference(): Promise<string> {
		const value = (await this.snapshot()).raw.locale;
		return typeof value === "string" ? value : "auto";
	}

	async readPreferences(): Promise<DesktopPreferences> {
		return (await this.snapshot()).preferences;
	}

	private async snapshot(): Promise<SettingsSnapshot> {
		const endpoint = "/api/v1/settings";
		return settings(
			await this.requestJson(endpoint, {
				headers: { Authorization: `Bearer ${this.webToken()}` },
			}),
			endpoint,
		);
	}

	async savePreferences(value: DesktopPreferences): Promise<void> {
		const endpoint = "/api/v1/settings/preferences";
		const ready = this.host(endpoint);
		const current = await this.snapshot();
		const updated = settings(
			await this.requestJson(endpoint, {
				method: "PUT",
				headers: {
					Authorization: `Bearer ${this.webToken()}`,
					"content-type": "application/json",
					"x-amazme-epoch": String(ready.hostEpoch),
				},
				body: JSON.stringify({
					preferences: {
						...current.raw,
						closeWindow: value.closeWindow,
						closeWindowPrompt: value.closeWindowPrompt,
						idleQuit: value.idleQuit,
					},
					expected_revision: current.revision,
				}),
			}),
			endpoint,
		);
		if (
			updated.preferences.closeWindow !== value.closeWindow ||
			updated.preferences.closeWindowPrompt !== value.closeWindowPrompt ||
			updated.preferences.idleQuit !== value.idleQuit
		) {
			throw new DesktopApiError("桌面设置保存确认结果不匹配", { endpoint, code: "preferences_mismatch" });
		}
	}
}
