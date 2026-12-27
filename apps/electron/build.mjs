import { execFileSync } from "node:child_process";
import {
	existsSync,
	mkdirSync,
	mkdtempSync,
	readdirSync,
	readFileSync,
	renameSync,
	rmSync,
	writeFileSync,
} from "node:fs";
import { createRequire } from "node:module";
import { join, resolve } from "node:path";
import { build } from "esbuild";
import { productVersion } from "./version.mjs";

if (process.platform !== "darwin") throw new Error("The desktop build requires macOS.");
process.chdir(import.meta.dirname);
const require = createRequire(import.meta.url);
const dev = process.argv[2] !== "--production";
const name = dev ? "AmazMe Dev" : "AmazMe";
const id = `app.amazingboom.amazme${dev ? ".dev" : ""}`;
const icon = dev ? "AppIconDev" : "AppIcon";
const metadata = JSON.parse(readFileSync("package.json", "utf8"));
const version = productVersion();
const output = resolve("build", `${name}.app`);
const run = (cmd, ...args) => execFileSync(cmd, args, { stdio: "inherit" });
run(process.execPath, require.resolve("electron/install.js"));
mkdirSync("build", { recursive: true });
const stage = mkdtempSync(resolve("build", ".stage-"));
const bundle = join(stage, `${name}.app`);
const contents = join(bundle, "Contents");
const resources = join(contents, "Resources");
const dir = join(resources, "app");

function brand(folder, suffix, identifier) {
	const plist = join(folder, "Info.plist");
	const title = name + suffix;
	for (const [key, value] of Object.entries({
		CFBundleName: title,
		CFBundleExecutable: title,
		CFBundleDisplayName: title,
		CFBundleIdentifier: identifier,
	})) {
		run("plutil", "-replace", key, "-string", value, plist);
	}
	renameSync(join(folder, "MacOS", `Electron${suffix}`), join(folder, "MacOS", title));
}

try {
	run("ditto", resolve(require("electron"), "../../.."), bundle);
	brand(contents, "", id);
	const framework = join(contents, "Frameworks");
	for (const file of readdirSync(framework)) {
		if (!file.startsWith("Electron Helper") || !file.endsWith(".app")) continue;
		const suffix = file.slice("Electron".length, -4);
		mkdirSync(join(framework, file, "Contents", "Resources"), { recursive: true });
		brand(
			join(framework, file, "Contents"),
			suffix,
			`${id}.${suffix.trim().replaceAll(/[()]/g, "").replace(" ", ".").toLowerCase()}`,
		);
		renameSync(join(framework, file), join(framework, `${name + suffix}.app`));
	}
	const plist = join(contents, "Info.plist");
	run("plutil", "-remove", "ElectronAsarIntegrity", plist);
	rmSync(join(resources, "default_app.asar"));
	rmSync(join(resources, "electron.icns"));
	run(
		"xcrun",
		"actool",
		"--platform",
		"macosx",
		"--minimum-deployment-target",
		"26.0",
		"--target-device",
		"mac",
		"--app-icon",
		icon,
		"--output-partial-info-plist",
		join(stage, "icon.plist"),
		"--compile",
		resources,
		resolve("assets", `${icon}.icon`),
	);
	run("plutil", "-replace", "CFBundleIconFile", "-string", `${icon}.icns`, plist);
	run("plutil", "-replace", "CFBundleIconName", "-string", icon, plist);
	run("plutil", "-replace", "CFBundleShortVersionString", "-string", version.display, plist);
	run("plutil", "-replace", "CFBundleVersion", "-string", version.numeric, plist);
	mkdirSync(dir);
	run(
		"xcrun",
		"clang",
		"-Wall",
		"-Werror",
		"-bundle",
		"-fobjc-arc",
		"-framework",
		"AppKit",
		"-framework",
		"UniformTypeIdentifiers",
		"-undefined",
		"dynamic_lookup",
		"-I",
		resolve(process.execPath, "../../include/node"),
		"file-promises.m",
		"-o",
		join(dir, "file-promises.node"),
	);
	writeFileSync(join(dir, "mark.png"), readFileSync("assets/mark.png"));
	writeFileSync(join(dir, "说明.txt"), readFileSync("help.txt"));
	run(
		"plutil",
		"-replace",
		"CFBundleURLTypes",
		"-json",
		JSON.stringify([{ CFBundleURLName: id, CFBundleURLSchemes: [id] }]),
		plist,
	);
	run("plutil", "-replace", "NSCameraUsageDescription", "-string", "仅在你允许页面使用摄像头时采集画面。", plist);
	run("plutil", "-replace", "NSMicrophoneUsageDescription", "-string", "仅在你允许页面使用麦克风时采集声音。", plist);
	writeFileSync(
		join(dir, "package.json"),
		JSON.stringify({ name: metadata.name, productName: name, version: version.numeric, main: "main.mjs" }),
	);
	const options = { bundle: true, external: ["electron"], conditions: ["source"], platform: "node", treeShaking: true };
	await build({
		...options,
		entryPoints: ["main.ts"],
		define: { AMAZME_VERSION: JSON.stringify(version.display) },
		format: "esm",
		outfile: join(dir, "main.mjs"),
		banner: {
			js: 'import {createRequire as makeRequire} from "node:module";const require=makeRequire(import.meta.url);',
		},
	});
	await build({ ...options, entryPoints: ["preload.ts"], format: "cjs", outfile: join(dir, "preload.cjs") });
	run("codesign", "--force", "--deep", "--sign", "-", bundle);
	run("codesign", "--verify", "--deep", "--strict", bundle);
	const previous = join(stage, "previous.app");
	if (existsSync(output)) renameSync(output, previous);
	try {
		renameSync(bundle, output);
	} catch (error) {
		if (existsSync(previous)) renameSync(previous, output);
		throw error;
	}
	console.log(output);
} finally {
	rmSync(stage, { recursive: true, force: true });
}
