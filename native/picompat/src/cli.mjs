#!/usr/bin/env node
import { ServiceHost } from "./service_host.mjs";
import { SessionHost } from "./session_host.mjs";

function parseCliArgs(argv) {
	let mode = "service";
	let cwd = process.cwd();
	const extensions = [];

	for (let i = 0; i < argv.length; i++) {
		const arg = argv[i];
		if (arg === "--mode" && argv[i + 1]) {
			mode = argv[++i];
		} else if (arg.startsWith("--mode=")) {
			mode = arg.slice("--mode=".length);
		} else if (arg === "--cwd" && argv[i + 1]) {
			cwd = argv[++i];
		} else if (arg.startsWith("--cwd=")) {
			cwd = arg.slice("--cwd=".length);
		} else if ((arg === "--extension" || arg === "-e") && argv[i + 1]) {
			extensions.push(argv[++i]);
		} else if (arg.startsWith("--extension=")) {
			extensions.push(arg.slice("--extension=".length));
		}
	}

	return { mode, cwd, extensions };
}

const { mode, cwd, extensions } = parseCliArgs(process.argv.slice(2));

if (mode !== "service" && mode !== "session") {
	process.stderr.write(`[pi-compat] Unknown --mode="${mode}". Expected "service" or "session".\n`);
	process.exit(2);
}

const host =
	mode === "service"
		? new ServiceHost({ defaultExtensions: extensions, defaultCwd: cwd, exitOnShutdown: true })
		: new SessionHost({ defaultExtensions: extensions, defaultCwd: cwd, exitOnShutdown: true });

process.on("SIGTERM", () => {
	host.close();
	process.exit(0);
});
process.on("SIGINT", () => {
	host.close();
	process.exit(0);
});

host.start();
