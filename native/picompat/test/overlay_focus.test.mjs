import assert from "node:assert/strict";
import { it } from "node:test";
import { HostUIBridge } from "../src/ui_bridge.mjs";

function fixture() {
	const updates = [];
	const bridge = new HostUIBridge({
		sessionId: "active", cwd: ".", themeMod: {},
		peer: { async callHost(method, params) { if (method === "ui.view_update") updates.push(params); } },
	});
	return { bridge, updates };
}

function panel(value) {
	return { focused: false, render: (width) => [value + " " + width], handleInput() {} };
}

it("keeps a non-capturing custom overlay out of the keyboard path until explicitly focused", async () => {
	const { bridge, updates } = fixture();
	const editor = panel("editor");
	bridge.tui.setFocus(editor);
	const item = panel("preview");
	let handle;
	const completed = bridge.createUIContext().custom(() => item, {
		overlay: true, overlayOptions: () => ({ nonCapturing: true, width: "50%" }),
		onHandle: (h) => { handle = h; },
	});
	await new Promise((r) => setImmediate(r));
	assert.equal(handle.isFocused(), false);
	assert.equal(bridge.tui.getFocus(), editor);
	assert.equal(updates.at(-1).node.nonCapturing, true);
	assert.deepEqual(updates.at(-1).node.lines, ["preview 40"]);
	assert.equal(bridge.handleUiEvent({ kind: "ansi_key", data: "a" }).handled, false);
	handle.focus();
	assert.equal(bridge.tui.getFocus(), item);
	assert.equal(handle.isFocused(), true);
	assert.ok(!updates.at(-1).node.nonCapturing);
	handle.unfocus();
	assert.equal(bridge.tui.getFocus(), editor);
	assert.equal(updates.at(-1).node.nonCapturing, true);
	handle.setHidden(true);
	assert.equal(updates.at(-1).node, null);
	handle.focus();
	assert.equal(bridge.tui.getFocus(), editor);
	handle.setHidden(false);
	assert.equal(updates.at(-1).node.nonCapturing, true);
	handle.hide();
	await completed;
	assert.equal(updates.at(-1).node, null);
	const count = updates.length;
	handle.focus();
	assert.equal(updates.length, count);
	assert.equal(bridge.tui.getFocus(), editor);
});

it("restores a still-mounted overlay after the top overlay releases capture", () => {
	const { bridge, updates } = fixture();
	const a = panel("A");
	const b = panel("B");
	const first = bridge.tui.showOverlay(a);
	const second = bridge.tui.showOverlay(b, { nonCapturing: true });
	assert.equal(first.isFocused(), true);
	assert.equal(second.isFocused(), false);
	assert.equal(bridge.tui.getFocus(), a);
	second.focus();
	assert.equal(first.isFocused(), false);
	assert.equal(second.isFocused(), true);
	second.unfocus();
	assert.equal(first.isFocused(), true);
	assert.equal(updates.findLast((r) => r.viewId === "overlay:2").node.nonCapturing, true);
	second.focus();
	first.hide();
	second.hide();
	assert.notEqual(bridge.tui.getFocus(), a);
	assert.equal(second.isFocused(), false);
});
