import * as fs from "node:fs";
import * as path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import { createEventBus } from "@earendil-works/pi-coding-agent";

let cachedPiModules = null;

async function getPiLoaderModules() {
	if (cachedPiModules) return cachedPiModules;
	const indexPath = fileURLToPath(import.meta.resolve("@earendil-works/pi-coding-agent"));
	const extDir = path.join(path.dirname(indexPath), "core", "extensions");
	const [loaderMod, jitiMod, virtualMod] = await Promise.all([
		import(pathToFileURL(path.join(extDir, "loader.js")).href),
		import(pathToFileURL(path.join(extDir, "jiti-loader.js")).href),
		import(pathToFileURL(path.join(extDir, "virtual-modules.js")).href),
	]);
	cachedPiModules = {
		createExtensionRuntime: loaderMod.createExtensionRuntime,
		loadExtensionFromFactory: loaderMod.loadExtensionFromFactory,
		createJiti: jitiMod.createJiti,
		VIRTUAL_MODULES: virtualMod.VIRTUAL_MODULES,
	};
	return cachedPiModules;
}

export const BUILTIN_TOOL_NAMES = new Set([
	"read",
	"bash",
	"edit",
	"write",
	"grep",
	"find",
	"ls",
	"powershell",
]);

function isExtensionFile(name) {
	return name.endsWith(".ts") || name.endsWith(".js") || name.endsWith(".mjs");
}

function readPiExtensionsFromPackageJson(dir) {
	const pkgPath = path.join(dir, "package.json");
	if (!fs.existsSync(pkgPath)) return null;
	try {
		const pkg = JSON.parse(fs.readFileSync(pkgPath, "utf8"));
		const declared = pkg?.pi?.extensions;
		if (Array.isArray(declared) && declared.length > 0) {
			const entries = [];
			for (const rel of declared) {
				if (typeof rel !== "string" || rel.length === 0) continue;
				const resolved = path.resolve(dir, rel);
				if (fs.existsSync(resolved)) {
					entries.push(resolved);
				}
			}
			if (entries.length > 0) return entries;
		}
	} catch {
		return null;
	}
	return null;
}

function resolveDirectoryEntries(dir) {
	const fromPkg = readPiExtensionsFromPackageJson(dir);
	if (fromPkg) return fromPkg;

	for (const candidate of ["index.ts", "index.js", "index.mjs"]) {
		const entry = path.join(dir, candidate);
		if (fs.existsSync(entry)) return [entry];
	}
	return null;
}

/**
 * Expand configured extension paths (files, package dirs, or extension container dirs)
 * without ever reading ~/.pi or untrusted project directories automatically.
 */
export function expandExtensionPaths(configuredPaths, cwd) {
	const resolvedPaths = [];
	const seen = new Set();

	const addPath = (p) => {
		const canonical = path.resolve(p);
		if (!seen.has(canonical)) {
			seen.add(canonical);
			resolvedPaths.push(canonical);
		}
	};

	for (const raw of configuredPaths ?? []) {
		if (typeof raw !== "string" || raw.trim().length === 0) continue;
		const resolved = path.isAbsolute(raw) ? raw : path.resolve(cwd, raw);
		if (!fs.existsSync(resolved)) {
			addPath(resolved);
			continue;
		}

		const stat = fs.statSync(resolved);
		if (!stat.isDirectory()) {
			addPath(resolved);
			continue;
		}

		const directEntries = resolveDirectoryEntries(resolved);
		if (directEntries) {
			for (const entry of directEntries) addPath(entry);
			continue;
		}

		const dirEntries = fs.readdirSync(resolved, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name));
		for (const entry of dirEntries) {
			const childPath = path.join(resolved, entry.name);
			if ((entry.isFile() || entry.isSymbolicLink()) && isExtensionFile(entry.name)) {
				addPath(childPath);
			} else if (entry.isDirectory() || entry.isSymbolicLink()) {
				const subEntries = resolveDirectoryEntries(childPath);
				if (subEntries) {
					for (const sub of subEntries) addPath(sub);
				}
			}
		}
	}

	return resolvedPaths;
}

/**
 * Load Pi 1.12.0 extensions using Pi's jiti loader and full VIRTUAL_MODULES
 * (@earendil-works/*, @mariozechner/*, typebox, @sinclair/typebox).
 *
 * When `execHandler` is supplied, `pi.exec()` delegates to it (with fallback to Pi's local exec).
 */
export async function loadPiExtensions({
	paths = [],
	cwd = process.cwd(),
	eventBus = createEventBus(),
	flagValues = {},
	execHandler = null,
} = {}) {
	const { createExtensionRuntime, loadExtensionFromFactory, createJiti, VIRTUAL_MODULES } = await getPiLoaderModules();
	const expanded = expandExtensionPaths(paths, cwd);
	const runtime = createExtensionRuntime();

	for (const [name, value] of Object.entries(flagValues ?? {})) {
		if (typeof value === "boolean" || typeof value === "string") {
			runtime.flagValues.set(name, value);
		}
	}

	const extensions = [];
	const errors = [];
	const warnings = [];

	const jiti = createJiti(import.meta.url, {
		moduleCache: false,
		virtualModules: VIRTUAL_MODULES,
		tryNative: false,
	});

	for (const extPath of expanded) {
		try {
			const canonical = fs.existsSync(extPath) ? fs.realpathSync(extPath) : extPath;
			const factory = await jiti.import(canonical, { default: true });
			if (typeof factory !== "function") {
				errors.push({
					path: extPath,
					error: `Extension does not export a valid factory function: ${extPath}`,
				});
				continue;
			}

			const wrappedFactory = execHandler
				? (api) => {
						const originalExec = api.exec.bind(api);
						const bridgedApi = Object.create(api, {
							exec: {
								enumerable: true,
								configurable: true,
								value: (command, args, options) => execHandler(command, args, options, originalExec),
							},
						});
						return factory(bridgedApi);
					}
				: factory;

			const extension = await loadExtensionFromFactory(wrappedFactory, cwd, eventBus, runtime, extPath);
			extension.resolvedPath = canonical;
			extensions.push(extension);
		} catch (err) {
			errors.push({
				path: extPath,
				error: `Failed to load extension: ${err instanceof Error ? err.message : String(err)}`,
			});
		}
	}

	// Re-apply explicit flagValues so caller-provided values override defaults
	for (const [name, value] of Object.entries(flagValues ?? {})) {
		if (typeof value === "boolean" || typeof value === "string") {
			runtime.flagValues.set(name, value);
		}
	}

	return {
		extensions,
		errors,
		warnings,
		runtime,
		eventBus,
		expandedPaths: expanded,
	};
}

/**
 * Collect declared tools, commands, shortcuts, flags, hooks, and message renderers
 * from loaded Pi extensions, including built-in override metadata.
 */
export function summarizeExtensions(extensions, builtinToolNames = BUILTIN_TOOL_NAMES) {
	const toolsByName = new Map();
	const commandsByName = new Map();
	const shortcutsByKey = new Map();
	const flagsByName = new Map();
	const hooksSet = new Set();
	const messageRenderersSet = new Set();

	for (const ext of extensions) {
		for (const eventName of ext.handlers.keys()) {
			hooksSet.add(eventName);
		}

		const extPath = typeof ext.path === "string" ? ext.path : "";

		// Last-registered-wins (matching Pi ExtensionRunner and AmazMe service override precedence).
		for (const [toolName, reg] of ext.tools.entries()) {
			const def = reg.definition;
			toolsByName.set(toolName, {
				name: def.name,
				label: def.label ?? def.name,
				description: def.description ?? "",
				parameters: def.parameters ?? { type: "object", properties: {} },
				promptSnippet: def.promptSnippet ?? "",
				promptGuidelines: Array.isArray(def.promptGuidelines) ? [...def.promptGuidelines] : [],
				exposure: def.exposure ?? "direct",
				defaultActive: def.defaultActive !== undefined ? Boolean(def.defaultActive) : undefined,
				executionMode: def.executionMode,
				annotations: def.annotations,
				overridesBuiltin: builtinToolNames.has(def.name),
				...(extPath ? { extensionPath: extPath } : {}),
			});
		}

		for (const cmd of ext.commands.values()) {
			commandsByName.set(cmd.name, {
				name: cmd.name,
				description: cmd.description ?? "",
				...(extPath ? { extensionPath: extPath } : {}),
			});
		}

		for (const [key, sc] of ext.shortcuts.entries()) {
			const k = String(key);
			shortcutsByKey.set(k.toLowerCase(), {
				key: k,
				description: sc.description ?? "",
			});
		}

		for (const [name, flag] of ext.flags.entries()) {
			flagsByName.set(name, {
				name: flag.name,
				type: flag.type,
				default: flag.default,
				description: flag.description ?? "",
			});
		}

		for (const customType of ext.messageRenderers.keys()) {
			messageRenderersSet.add(customType);
		}
	}

	return {
		tools: [...toolsByName.values()],
		commands: [...commandsByName.values()],
		shortcuts: [...shortcutsByKey.values()],
		flags: [...flagsByName.values()],
		hooks: [...hooksSet.values()],
		messageRenderers: [...messageRenderersSet.values()],
	};
}
