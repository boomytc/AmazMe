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

const WEB_TARGETS = ["@amazme/codemode", "@amazme/web"];

export function webBuildFingerprint(root, plan) {
	return workspaceSourceFingerprint(root, plan, ["scripts/dev-web.mjs"]);
}

export function webRequiredOutputs(root) {
	return [
		join(root, "packages", "codemode", "dist", "index.js"),
		...["index.html", "page.js", "page.css"].map((name) => join(root, "packages", "web", "dist", "page", name)),
	];
}

export function webBuildOutputs(root) {
	return [
		join(root, "packages", "codemode", "dist"),
		join(root, "packages", "web", "dist", "page"),
	];
}

export function webOutputFingerprint(output, requiredFiles = []) {
	return workspaceOutputFingerprint(output, requiredFiles);
}

export function webBuildState(root) {
	return resolve(root, process.env.AMAZME_DEV_WEB_BUILD_STATE || join(".artifacts", "dev-web-build.sha256"));
}

export function webBuildIsCurrent(state, fingerprint, output, requiredFiles = []) {
	return buildCacheIsCurrent(state, fingerprint, output, requiredFiles);
}

export function writeWebBuildState(state, fingerprint, output, requiredFiles = []) {
	writeBuildCacheState(state, fingerprint, output, requiredFiles);
}

async function checkOrBuild(root, lock) {
	const plan = await workspaceBuildPlan(root, WEB_TARGETS);
	const fingerprint = webBuildFingerprint(root, plan);
	const state = webBuildState(root);
	const outputs = webBuildOutputs(root);
	const required = webRequiredOutputs(root);
	const current = webBuildIsCurrent(state, fingerprint, outputs, required);
	if (process.argv.includes("--check-build")) {
		if (!current) throw new Error("Web 源码构建已过期，请先运行 npm run dev:web -- --build-only");
		return;
	}
	if (!current) {
		const result = spawnSync(
			process.execPath,
			[fileURLToPath(new URL("./build-workspace-dependencies.mjs", import.meta.url)), ...WEB_TARGETS],
			{ cwd: root, stdio: lockStdio(lock) },
		);
		if (result.error) throw result.error;
		if (result.status !== 0) throw new Error(`Web 依赖构建失败: ${result.status ?? 1}`);
		if (webBuildFingerprint(root, plan) !== fingerprint) throw new Error("Web 源码在构建期间发生变化，请重新构建");
		writeWebBuildState(state, fingerprint, outputs, required);
	}
}

async function main() {
	const root = fileURLToPath(new URL("..", import.meta.url));
	const args = process.argv.slice(2);
	const wantsHelp = args.some((arg) => arg === "--help" || arg === "-h");
	const buildOnly = args.includes("--build-only");
	const checkBuild = args.includes("--check-build");

	if (!wantsHelp) {
		const lock = heldWorkspaceLock(root);
		if (lock === undefined) {
			const mode = checkBuild ? "--check-build" : "--build-only";
			const status = runWithWorkspaceLock(root, [fileURLToPath(import.meta.url), mode]);
			if (status !== 0) { process.exitCode = status; return; }
		} else {
			await checkOrBuild(root, lock);
		}
	}
	if (buildOnly || checkBuild) return;

	const backend = backendExecutablePath(root);
	const child = spawn(backend, ["web", ...args], {
		cwd: root, stdio: "inherit",
		env: { ...process.env, AMAZME_NODE: process.env.AMAZME_NODE || process.execPath },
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
