#!/usr/bin/env node

import { spawnSync } from "node:child_process";
import { existsSync } from "node:fs";
import { join, resolve } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

export function venvPythonPath(root, platform = process.platform) {
	return platform === "win32"
		? join(root, "backend", ".venv", "Scripts", "python.exe")
		: join(root, "backend", ".venv", "bin", "python");
}

export function resolvePython(root, explicit = process.env.AMAZME_PYTHON, platform = process.platform) {
	if (typeof explicit === "string" && explicit.trim().length > 0) return explicit.trim();
	const venv = venvPythonPath(root, platform);
	if (existsSync(venv)) return venv;
	const candidates = platform === "win32" ? ["python", "python3"] : ["python3", "python"];
	for (const candidate of candidates) {
		const probe = spawnSync(candidate, ["--version"], { stdio: "ignore" });
		if (!probe.error && probe.status === 0) return candidate;
	}
	return platform === "win32" ? "python" : "python3";
}

export function backendExecutablePath(root, explicit = process.env.AMAZME_PYTHON_BACKEND, platform = process.platform) {
	const fallback = join(
		"backend",
		".venv",
		platform === "win32" ? "Scripts" : "bin",
		platform === "win32" ? "amazme-backend.exe" : "amazme-backend",
	);
	return resolve(root, explicit && explicit.trim().length > 0 ? explicit.trim() : fallback);
}

if (process.argv[1] && import.meta.url === pathToFileURL(resolve(process.argv[1])).href) {
	const root = fileURLToPath(new URL("..", import.meta.url));
	const args = process.argv.slice(2);
	if (args.length === 0) {
		console.error("Usage: node scripts/python.mjs <python-args...>");
		process.exit(2);
	}
	const result = spawnSync(resolvePython(root), args, { cwd: process.cwd(), stdio: "inherit" });
	if (result.error) {
		console.error(result.error.message);
		process.exit(1);
	}
	process.exit(result.status ?? 1);
}
