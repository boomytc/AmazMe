// The Files pane's tree on a desktop (`files-tree.tsx`, `folders.ts`, `uploads.ts`) in a browser on the real server: a
// file dropped on a folder's row lands in that folder, its card under the folder (which opens) until it landed; a
// failed upload says why and Retry sends it again. A folder's next page at its More row is `pane.component.test.tsx`'s
// (ERNDL-1768). Skipped without `PI_ROAM_BROWSER_TESTS=1` and `CHROMIUM_BIN`.

import assert from "node:assert/strict";
import { mkdir, readFile, rm } from "node:fs/promises";
import { join } from "node:path";
import { describe, it } from "node:test";
import { BROWSER_SKIP, DESKTOP, SHOTS } from "@earendil-works/pi-roam/v1/testing";
import { address } from "../../../test/coding-area.ts";
import { drop, filesWorld, holdCall, lists, noErrors, piece, showing } from "./files-world.ts";

describe("the Files pane's tree", { skip: BROWSER_SKIP }, () => {
	it("offers native actions on a local row and keeps the normal click for opening a tab", async () => {
		const w = await filesWorld(DESKTOP);
		try {
			const { page } = w;
			const { browser } = page;
			await browser.call("Page.addScriptToEvaluateOnNewDocument", {
				source: `window.requests=[]; window.webkit={messageHandlers:{amazmeFiles:{postMessage:async r=>window.requests.push(r)}}}`,
			});
			await page.open(address(w.path, piece(w, w.dir)));
			await showing(w, w.dir);
			await lists(w, "a.txt");
			const row = '[data-files-entry="a.txt"]';
			await browser.evaluate(`(()=>{
				const item=document.querySelector('${row}');
				item.focus();
				for(const opts of [{key:" "},{key:"Enter",metaKey:true},{key:"S",metaKey:true,shiftKey:true}])
					item.dispatchEvent(new KeyboardEvent("keydown",{bubbles:true,cancelable:true,...opts}));
			})()`);
			assert.deepEqual(
				await browser.evaluate("window.requests"),
				["preview", "reveal", "save"].map((action) => ({ action, path: join(w.dir, "a.txt") })),
			);
			const box = await browser.box(row);
			for (const type of ["mousePressed", "mouseReleased"])
				await browser.call("Input.dispatchMouseEvent", {
					type,
					button: "right",
					clickCount: 1,
					x: box.x + 10,
					y: box.y + box.height / 2,
				});
			await browser.settled("[data-files-context-menu]");
			const items = await browser.text("[data-files-context-menu]");
			assert.match(items, /Quick Look/);
			assert.match(items, /Show in Finder/);
			assert.match(items, /Save As/);
			await browser.escape();
			await browser.wait('!document.querySelector("[data-files-context-menu]")');
			await browser.click(row);
			await browser.wait('document.querySelector("[data-files-file-menu-button]")');
			await browser.click("[data-files-file-menu-button]");
			await browser.wait('document.querySelector("[data-files-file-menu]")?.textContent.includes("Show in Finder")');
			noErrors(w);
		} finally {
			await w.close();
		}
	});

	it("pastes files into a focused folder and drops onto its child without uploading to the root", async () => {
		const w = await filesWorld(DESKTOP);
		try {
			const { page } = w;
			await page.open(address(w.path, piece(w, w.dir)));
			await showing(w, w.dir);
			await lists(w, "src");
			const accepted = await page.browser.evaluate(`(()=>{
				const item=document.querySelector('[data-files-entry="src"]');
				item.focus();
				const data=new DataTransfer();
				const paste=()=>item.dispatchEvent(new ClipboardEvent("paste",{bubbles:true, cancelable:true,clipboardData:data}));
				data.setData("text/plain","text only");
				const text=paste();
				data.items.add(new File(["pasted"],"clipboard.txt"));
				return [text,paste()];
			})()`);
			assert.deepEqual(accepted, [true, false]);
			await lists(w, "clipboard.txt");
			await drop(w, "neighbor.txt", "dropped", '[data-files-entry="app.ts"]');
			await lists(w, "neighbor.txt");
			assert.equal(await readFile(join(w.dir, "src", "clipboard.txt"), "utf8"), "pasted");
			assert.equal(await readFile(join(w.dir, "src", "neighbor.txt"), "utf8"), "dropped");
			noErrors(w);
		} finally {
			await w.close();
		}
	});

	it("land a file dropped on a folder's row in that folder, its card under the folder until it landed", async () => {
		const w = await filesWorld(DESKTOP);
		try {
			const { page } = w;
			await page.open(address(w.path, piece(w, w.dir)));
			await showing(w, w.dir);
			await lists(w, "src");
			// The folder's menu: Upload here….
			await page.browser.click(`[data-files-folder-menu=${JSON.stringify(join(w.dir, "src"))}]`);
			await page.browser.wait(`document.querySelector("[data-files-upload-here]") !== null`);
			await page.browser.screenshot(join(SHOTS, "files-pane-menu-desktop.png"));
			await page.browser.escape();
			await page.browser.wait(`document.querySelector("[data-files-upload-here]") === null`);
			// The answer of the name's check held back: the card shows under the folder, which opened.
			await holdCall(w, "dropped.ts", 1);
			await drop(w, "dropped.ts", "dropped into src", '[data-files-entry="src"]');
			await page.browser.wait("window.heldCall !== undefined");
			await page.browser.wait(`document.querySelector('[data-files-upload-row="dropped.ts"]') !== null`);
			await lists(w, "app.ts");
			await page.browser.screenshot(join(SHOTS, "files-pane-upload-desktop.png"));
			await page.browser.evaluate("window.heldCall()");
			await lists(w, "dropped.ts");
			assert.equal(await readFile(join(w.dir, "src", "dropped.ts"), "utf8"), "dropped into src", "landed in src");
			await page.browser.wait(`document.querySelector("[data-files-upload-row]") === null`);
			noErrors(w);
		} finally {
			await w.close();
		}
	});

	it("say why an upload failed, and Retry sends it again", async () => {
		const w = await filesWorld(DESKTOP);
		try {
			const { page } = w;
			await page.open(address(w.path, piece(w, w.dir)));
			await showing(w, w.dir);
			await lists(w, "src");
			// The folder gone under its row: the name's check fails.
			await rm(join(w.dir, "src"), { recursive: true });
			await drop(w, "again.txt", "sent again", '[data-files-entry="src"]');
			await page.browser.wait(
				`document.querySelector('[data-files-upload-row="again.txt"]')?.dataset.filesUploadState === "failed"`,
			);
			await mkdir(join(w.dir, "src"));
			await page.browser.click(`[data-files-upload-row="again.txt"] [data-files-retry]`);
			await page.browser.wait(`document.querySelector('[data-files-upload-row="again.txt"]') === null`);
			assert.equal(await readFile(join(w.dir, "src", "again.txt"), "utf8"), "sent again", "Retry landed it");
			assert.deepEqual(w.page.browser.errors, []);
		} finally {
			await w.close();
		}
	});
});
