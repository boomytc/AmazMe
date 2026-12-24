// A name renamed in place (`title-in-place.tsx`) on page stand-ins, inside a dialog (as the person's own modal route or
// a sheet holds one): Escape in its field ends the edit alone, the innermost active thing taking the key, the dialog
// open; the next Escape closes the dialog.

import assert from "node:assert/strict";
import { afterEach, beforeEach, describe, it } from "node:test";
import { Modal } from "@earendil-works/elanor-react";
import { BACKGROUND_CONTEXT as context } from "@earendil-works/pi-roam/v1";
import { type PageStandIns, pageStandIns } from "@earendil-works/pi-roam/v1/testing/page";
import { fireEvent, waitFor } from "@testing-library/dom";
import { useState } from "react";
import { TitleInPlace } from "../title-in-place.tsx";

/** A dialog holding a renamable name, until it closes. */
function Dialog() {
	const [open, setOpen] = useState(true);
	return open ? (
		<Modal.Root onOpenChange={(next) => setOpen(next)} open>
			<Modal.Portal>
				<Modal.Popup data-dialog="">
					<TitleInPlace name="Plan" onRename={async () => {}} />
				</Modal.Popup>
			</Modal.Portal>
		</Modal.Root>
	) : (
		<p>closed</p>
	);
}

// Review round 2 (A.7): Escape in the field closed the dialog with the edit.
describe("a name renamed in place, in a dialog", () => {
	let page: PageStandIns;

	beforeEach(async () => {
		page = await pageStandIns({ builtIns: ["things"] }, context);
	});

	afterEach(() => page.close(context));

	it("keeps the field focused for IME confirmation and saves once on ordinary Enter", async () => {
		const names: string[] = [];
		page.render(<TitleInPlace name="Plan" onRename={async (name) => names.push(name)} />);
		await waitFor(() => assert.ok(document.querySelector("[data-things-rename-open]")));
		await page.user.click(document.querySelector("[data-things-rename-open]")!);
		const field = await page.screen.findByRole("textbox");
		fireEvent.change(field, { target: { value: "计划" } });
		fireEvent.keyDown(field, { key: "Enter", isComposing: true });
		fireEvent.keyDown(field, { key: "Enter", keyCode: 229 });
		assert.ok(document.activeElement === field, "IME confirmation keeps the name field focused");
		assert.deepEqual(names, []);
		await page.user.keyboard("{Enter}");
		await waitFor(() => assert.ok(!field.isConnected));
		assert.deepEqual(names, ["计划"]);
	});

	it("ends the edit at Escape in its field, the dialog open; the next Escape closes the dialog", async () => {
		page.render(<Dialog />);
		await waitFor(() => assert.ok(document.querySelector("[data-things-rename-open]") !== null));
		await page.user.click(document.querySelector("[data-things-rename-open]")!);
		await waitFor(() =>
			assert.ok(document.activeElement?.hasAttribute("data-things-rename") === true, "the field focused"),
		);
		await page.user.keyboard("{Escape}");
		await waitFor(() => assert.ok(document.querySelector("[data-things-rename]") === null, "the edit ended"));
		assert.ok(document.querySelector("[data-dialog]") !== null, "the dialog stays");
		await page.user.keyboard("{Escape}");
		await page.screen.findByText("closed");
		assert.deepEqual(page.errors, []);
	});
});
