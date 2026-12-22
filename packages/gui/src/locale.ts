import { matchLocale, resolveLocale } from "@amazme/web/locale";
import type { Locale } from "@amazme/web/locale";

const MAX_LOCALE_LENGTH = 32;

/** Parse a renderer-reported locale tag (`zh`, `en`, `zh-Hans`, `en-US`) into a shipped locale. */
export function parseDesktopLocale(value: unknown): Locale | undefined {
	if (typeof value !== "string") return undefined;
	const trimmed = value.trim();
	if (trimmed.length === 0 || trimmed.length > MAX_LOCALE_LENGTH) return undefined;
	if (!/^(en|zh)(-|$)/iu.test(trimmed)) return undefined;
	return matchLocale([trimmed]);
}

/** Use the renderer's reported language when available; saved preferences cover startup and crashes. */
export function desktopLocale(preference: string | undefined, languages: readonly string[], rendererLocale?: unknown): Locale {
	return parseDesktopLocale(rendererLocale) ?? resolveLocale(preference, languages);
}
