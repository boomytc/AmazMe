// A hidden renderer exercises the sandboxed preload in Chromium without synthesizing any mouse input.
import assert from "node:assert/strict";
import { createServer } from "node:http";
import { dirname } from "node:path";
import { app, BrowserWindow } from "electron";

const preload = process.argv[2];
app.setPath("userData", dirname(preload));
app.dock.hide();
const server = createServer((_request, response) => {
	response.setHeader("Content-Type", "text/html");
	response.end(`<!doctype html>
		<header data-top-bar="desktop" style="--app-region:drag">
			<button>Back</button><a href="/">Home</a><input><span draggable="true">File</span>
		</header>
		<div data-coding-title-row></div>
		<div data-title-row="up"><main>
			<div data-pane-tabs data-top-band><span data-pane-tab><button role="tab">Tab</button></span></div>
			<div data-pane-divider data-top-band></div><article>Editor</article>
		</main></div>`);
});

async function verify() {
	await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));
	const origin = `http://127.0.0.1:${server.address().port}`;
	const win = new BrowserWindow({
		show: false,
		titleBarStyle: "hidden",
		webPreferences: {
			sandbox: true,
			contextIsolation: true,
			preload,
			additionalArguments: [`--amazme-origin=${origin}`],
		},
	});
	await win.loadURL(origin);
	const regions = (script = "") =>
		win.webContents.executeJavaScript(`(() => {
			${script}
			const region = selector => getComputedStyle(document.querySelector(selector)).getPropertyValue("app-region");
			return {
				bar: region("header"), button: region("header button"), link: region("a"), input: region("input"),
				file: region("[draggable]"), spacer: region("[data-coding-title-row]"), layout: region("[data-title-row]"),
				content: region("main"), band: region("[data-pane-tabs]"), tab: region("[data-pane-tab]"),
				divider: region("[data-pane-divider]"), editor: region("article")
			};
		})()`);
	const controls = {
		button: "no-drag",
		link: "no-drag",
		input: "no-drag",
		file: "no-drag",
		spacer: "drag",
		tab: "no-drag",
	};
	const normal = { ...controls, layout: "none", content: "none", editor: "none", divider: "none" };
	assert.deepEqual(await regions(), { ...normal, bar: "drag", band: "drag" });
	const shared = await regions('document.querySelector("header").dataset.topBar = "row"');
	assert.deepEqual(shared, { ...normal, bar: "none", band: "drag" });
	const down = await regions('document.querySelector("[data-title-row]").dataset.titleRow = "down"');
	assert.deepEqual(down, {
		...controls,
		bar: "none",
		layout: "drag",
		content: "no-drag",
		band: "no-drag",
		divider: "no-drag",
		editor: "no-drag",
	});
	win.destroy();
}

app
	.whenReady()
	.then(verify)
	.then(
		() => {
			server.close();
			console.log("titlebar verified");
			app.exit(0);
		},
		(error) => {
			console.error(error);
			app.exit(1);
		},
	);
