import { createHash } from "node:crypto";
import { existsSync, lstatSync, mkdirSync, readFileSync, readdirSync, writeFileSync } from "node:fs";
import { dirname, join, relative, resolve } from "node:path";
import { workspacePackages } from "./workspace-packages.mjs";

const ROOT_FINGERPRINT_FILES = [
	"package.json",
	"package-lock.json",
	"node_modules/.package-lock.json",
	"tsconfig.base.json",
	"tsconfig.browser.json",
	"tsconfig.node.json",
	"scripts/build-cache.mjs",
	"scripts/build-workspace-dependencies.mjs",
	"scripts/python.mjs",
	"scripts/workspace-lock.mjs",
	"scripts/workspace-packages.mjs",
];

function hashFile(hash, root, path) {
	if (lstatSync(path).isSymbolicLink()) throw new Error(`构建指纹不支持符号链接: ${path}`);
	hash.update(relative(root, path).replaceAll("\\", "/")).update("\0").update(readFileSync(path)).update("\0");
}

function hashDirectory(hash, root, directory) {
	const entries = readdirSync(directory, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name));
	for (const entry of entries) {
		const path = join(directory, entry.name);
		if (entry.isSymbolicLink()) throw new Error(`构建指纹不支持符号链接: ${path}`);
		if (entry.isDirectory()) hashDirectory(hash, root, path);
		else if (entry.isFile()) hashFile(hash, root, path);
	}
}

export function workspaceSourceFingerprint(root, plan, extraScripts = []) {
	const hash = createHash("sha256");
	for (const name of [...ROOT_FINGERPRINT_FILES, ...extraScripts]) {
		const path = join(root, name);
		if (existsSync(path)) hashFile(hash, root, path);
	}
	const packages = workspacePackages(root);
	for (const { name } of plan) {
		const pkg = packages.get(name);
		if (pkg === undefined) throw new Error(`Unknown workspace package: ${name}`);
		const entries = readdirSync(pkg.directory, { withFileTypes: true }).sort((a, b) => a.name.localeCompare(b.name));
		for (const entry of entries) {
			const path = join(pkg.directory, entry.name);
			if (
				entry.isSymbolicLink() &&
				(["assets", "src", "package.json", "tsconfig.json", "tsconfig.build.json"].includes(entry.name) ||
					entry.name.endsWith(".mjs"))
			) {
				throw new Error(`构建指纹不支持符号链接: ${path}`);
			}
			if (entry.isDirectory() && ["assets", "src"].includes(entry.name)) {
				hashDirectory(hash, root, path);
			} else if (
				entry.isFile() &&
				(entry.name === "package.json" || /^tsconfig(?:\.build)?\.json$/.test(entry.name) || entry.name.endsWith(".mjs"))
			) {
				hashFile(hash, root, path);
			}
		}
	}
	return hash.digest("hex");
}

export function workspaceOutputFingerprint(output, requiredFiles = []) {
	for (const file of requiredFiles) {
		if (!existsSync(file)) return undefined;
		const stat = lstatSync(file);
		if (stat.isSymbolicLink()) throw new Error(`构建指纹不支持符号链接: ${file}`);
		if (!stat.isFile()) return undefined;
	}
	const hash = createHash("sha256");
	const uniquePaths = [];
	const seen = new Set();
	for (const path of Array.isArray(output) ? output : [output]) {
		const normalized = resolve(path);
		if (seen.has(normalized)) continue;
		seen.add(normalized);
		uniquePaths.push(normalized);
	}
	for (const path of uniquePaths) {
		if (!existsSync(path)) return undefined;
		const stat = lstatSync(path);
		if (stat.isSymbolicLink()) throw new Error(`构建指纹不支持符号链接: ${path}`);
		if (stat.isDirectory()) hashDirectory(hash, path, path);
		else hashFile(hash, dirname(path), path);
		hash.update("\0");
	}
	return hash.digest("hex");
}

export function buildCacheIsCurrent(stateFile, inputFingerprint, outputPaths, requiredFiles = []) {
	try {
		const saved = JSON.parse(readFileSync(stateFile, "utf8"));
		const currentOutput = workspaceOutputFingerprint(outputPaths, requiredFiles);
		return currentOutput !== undefined && saved.input === inputFingerprint && saved.output === currentOutput;
	} catch {
		return false;
	}
}

export function writeBuildCacheState(stateFile, inputFingerprint, outputPaths, requiredFiles = []) {
	const outputFingerprint = workspaceOutputFingerprint(outputPaths, requiredFiles);
	if (outputFingerprint === undefined) throw new Error("构建缺少必要产物");
	mkdirSync(dirname(stateFile), { recursive: true });
	writeFileSync(stateFile, `${JSON.stringify({ input: inputFingerprint, output: outputFingerprint })}\n`);
}
