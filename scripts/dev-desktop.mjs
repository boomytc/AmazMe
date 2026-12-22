#!/usr/bin/env node

import { spawn, spawnSync } from "node:child_process";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
import {
	buildCacheIsCurrent,
	workspaceOutputFingerprint,
	workspaceSourceFingerprint,
	writeBuildCacheState,
} from "./build-cache.mjs";
import { workspaceBuildPlan } from "./build-workspace-dependencies.mjs";
import { backendExecutablePath } from "./python.mjs";
import { heldWorkspaceLock, lockStdio, runWithWorkspaceLock } from "./workspace-lock.mjs";

const DESKTOP_TARGETS = ["@amazme/codemode", "@amazme/gui"];

export function desktopBuildFingerprint(root, plan) {
	return workspaceSourceFingerprint(root, plan, ["scripts/dev-desktop.mjs"]);
}

export function desktopRequiredOutputs(root) {
	return [
		join(root, "packages", "codemode", "dist", "index.js"),
		...["assets.js", "locale.js", "strings.js", "errors.js"].map((name) => join(root, "packages", "web", "dist", name)),
		...["index.html", "page.js", "page.css"].map((name) => join(root, "packages", "web", "dist", "page", name)),
		...["main.js", "start.js", "preload.cjs"].map((name) => join(root, "packages", "gui", "dist", name)),
	];
}

export function desktopBuildOutputs(root) {
	return [
		join(root, "packages", "codemode", "dist"),
		join(root, "packages", "web", "dist"),
		join(root, "packages", "gui", "dist"),
	];
}

export function desktopOutputFingerprint(output, requiredFiles = []) {
	return workspaceOutputFingerprint(output, requiredFiles);
}

export function desktopBuildState(root) {
	return resolve(root, process.env.AMAZME_DEV_DESKTOP_BUILD_STATE || join(".artifacts", "dev-desktop-build.sha256"));
}

export function desktopBuildIsCurrent(state, fingerprint, output, requiredFiles = []) {
	return buildCacheIsCurrent(state, fingerprint, output, requiredFiles);
}

export function writeDesktopBuildState(state, fingerprint, output, requiredFiles = []) {
	writeBuildCacheState(state, fingerprint, output, requiredFiles);
}

async function checkOrBuild(root, lock) {
	const plan = await workspaceBuildPlan(root, DESKTOP_TARGETS);
	const fingerprint = desktopBuildFingerprint(root, plan);
	const state = desktopBuildState(root);
	const outputs = desktopBuildOutputs(root);
	const required = desktopRequiredOutputs(root);
	const current = desktopBuildIsCurrent(state, fingerprint, outputs, required);
	if (process.argv.includes("--check-build")) {
		if (!current) throw new Error("桌面源码构建已过期，请先运行 npm run dev:desktop -- --build-only");
		return;
	}
	if (!current) {
		const result = spawnSync(
			process.execPath,
			[fileURLToPath(new URL("./build-workspace-dependencies.mjs", import.meta.url)), ...DESKTOP_TARGETS],
			{ cwd: root, stdio: lockStdio(lock) },
		);
		if (result.error) throw result.error;
		if (result.status !== 0) throw new Error(`桌面依赖构建失败: ${result.status ?? 1}`);
		if (desktopBuildFingerprint(root, plan) !== fingerprint) throw new Error("桌面源码在构建期间发生变化，请重新构建");
		writeDesktopBuildState(state, fingerprint, outputs, required);
	}
}

async function main() {
	const root = fileURLToPath(new URL("..", import.meta.url));
	const backend = backendExecutablePath(root);
	const lock = heldWorkspaceLock(root);
	if (lock === undefined) {
		const mode = process.argv.includes("--check-build") ? "--check-build" : "--build-only";
		const status = runWithWorkspaceLock(root, [fileURLToPath(import.meta.url), mode]);
		if (status !== 0) { process.exitCode = status; return; }
	} else {
		await checkOrBuild(root, lock);
	}
	if (process.argv.includes("--build-only") || process.argv.includes("--check-build")) return;

	const cli = process.env.npm_execpath;
	const executable = cli ? process.execPath : process.platform === "win32" ? "npm.cmd" : "npm";
	const child = spawn(executable, [...(cli ? [cli] : []), "start", "--workspace", "@amazme/gui"], {
		cwd: root, stdio: "inherit", shell: !cli && process.platform === "win32",
		env: { ...process.env, AMAZME_PYTHON_BACKEND: backend },
	});
	const interrupt = () => child.kill("SIGINT");
	const terminate = () => child.kill("SIGTERM");
	process.on("SIGINT", interrupt);
	process.on("SIGTERM", terminate);
	child.once("error", (error) => { console.error(error.message); process.exitCode = 1; });
	child.once("exit", (code, signal) => {
		process.off("SIGINT", interrupt);
		process.off("SIGTERM", terminate);
		process.exitCode = code ?? (signal === "SIGINT" ? 130 : 1);
	});
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
	main().catch((error) => { console.error(error.message); process.exitCode = 1; });
}
