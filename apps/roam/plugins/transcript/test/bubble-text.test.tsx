// The reader's disclosure in a real browser: activation, focus, visits and a change of line wrapping.
import assert from "node:assert/strict";
import { it } from "node:test";
import { Message } from "@earendil-works/elanor-react";
import { componentPage } from "@earendil-works/pi-roam/v1/testing/component";
import { waitFor } from "@testing-library/dom";
import type { ReactNode } from "react";
import { BubbleText } from "../rows/bubble-text.tsx";

function MessageBox({ children, expand }: { children: ReactNode; expand?: object }) {
	return (
		<Message.Root time="11:32" align="end">
			<Message.Bubble>
				<BubbleText kind="own" expand={expand} time="11:32">
					{children}
				</BubbleText>
				<Message.Info data-bubble-time="">
					<Message.Status />
					<Message.Time dateTime="2026-01-01T11:32:00Z" />
				</Message.Info>
			</Message.Bubble>
		</Message.Root>
	);
}

const long = <p style={{ whiteSpace: "pre-wrap" }}>{"line\n".repeat(40)}last</p>;

it("routes Enter and Space through one labelled button and opens each new visit once", async () => {
	const page = await componentPage({ builtIns: [] });
	page.render(<MessageBox>{long}</MessageBox>);
	const control = await page.screen.findByRole("button", { name: "Show more" });
	const body = document.getElementById(control.getAttribute("aria-controls")!)!;
	assert.ok(body.hasAttribute("data-own-text"));
	await page.user.tab();
	assert.ok(document.activeElement === control, "the disclosure keeps focus");
	assert.equal(getComputedStyle(control).opacity, "1");
	await page.user.keyboard("{Enter}");
	await waitFor(() => assert.equal(control.getAttribute("aria-expanded"), "true"));
	assert.equal(control.textContent, "Show less");
	assert.ok(body.scrollHeight > body.clientHeight);
	await page.user.keyboard(" ");
	await waitFor(() => assert.equal(control.getAttribute("aria-expanded"), "false"));
	const visit = {};
	page.render(<MessageBox expand={visit}>{long}</MessageBox>);
	await waitFor(() => assert.equal(body.scrollHeight, body.clientHeight));
	await page.user.click(control);
	page.render(<MessageBox expand={visit}>{long}</MessageBox>);
	await waitFor(() => assert.equal(control.getAttribute("aria-expanded"), "false"));
	page.render(<MessageBox expand={{}}>{long}</MessageBox>);
	await waitFor(() => assert.equal(control.getAttribute("aria-expanded"), "true"));
});

it("keeps a nested control usable below the cut without toggling on its press", async () => {
	const page = await componentPage({ builtIns: [] });
	let pressed = 0;
	page.render(
		<MessageBox>
			{long}
			<button onClick={() => pressed++} type="button">
				Mention
			</button>
		</MessageBox>,
	);
	const control = await page.screen.findByRole("button", { name: "Show more" });
	const target = page.screen.getByRole("button", { name: "Mention" });
	await page.user.tab();
	await waitFor(() => assert.equal(control.getAttribute("aria-expanded"), "true"));
	assert.ok(document.activeElement === target, "the mention keeps focus");
	const body = document.getElementById(control.getAttribute("aria-controls")!)!;
	assert.ok(target.getBoundingClientRect().bottom <= body.getBoundingClientRect().bottom + 1);
	await page.user.click(target);
	assert.equal(pressed, 1);
	assert.equal(control.getAttribute("aria-expanded"), "true");
});

it("counts the text alone when the timestamp wraps, and remeasures a narrower pane", async () => {
	const page = await componentPage({ builtIns: [] });
	const render = (width: number) =>
		page.render(
			<div data-row="" style={{ width }}>
				<MessageBox>
					<p style={{ whiteSpace: "pre-wrap" }}>{"1\n2\n3\n4\nA longer last line"}</p>
				</MessageBox>
			</div>,
		);
	render(200);
	await page.screen.findByText("11:32");
	assert.ok(page.screen.queryByRole("button") === null, "short messages need no disclosure");
	render(125);
	await page.screen.findByRole("button", { name: "Show more" });
	render(200);
	await waitFor(() => assert.ok(page.screen.queryByRole("button") === null, "short messages need no disclosure"));
});

it("keeps one inline time, focused mentions and selected words when the pane narrows and widens", async () => {
	const page = await componentPage({ builtIns: [] });
	const render = (width: number) =>
		page.render(
			<div style={{ width }}>
				<MessageBox>
					<p>
						<button type="button">Ref</button> <span>Selected words</span>
						{" more words".repeat(9)}
					</p>
				</MessageBox>
			</div>,
		);
	render(640);
	const target = await page.screen.findByRole("button", { name: "Ref" });
	const selected = page.screen.getByText("Selected words");
	const stamp = () => page.screen.getByText("11:32");
	const selection = window.getSelection()!;
	target.focus();
	selection.selectAllChildren(selected);
	for (const width of [135, 640]) {
		render(width);
		await waitFor(() => assert.equal(!!page.screen.queryByRole("button", { name: "Show more" }), width === 135));
		assert.ok(document.activeElement === target, "the mention keeps focus");
		assert.equal(selection.toString(), "Selected words");
		assert.ok(stamp().isConnected);
	}
	const line = target.closest("p")!.getBoundingClientRect();
	assert.ok(stamp().getBoundingClientRect().top < line.bottom, "the time fits on the final line");
});

it("keeps a report's open details mounted when its contents first cross the cut", async () => {
	const page = await componentPage({ builtIns: [] });
	page.render(
		<Message.Root>
			<Message.Bubble>
				<BubbleText kind="report" expand={undefined}>
					<details>
						<summary>Checks</summary>
						{long}
					</details>
				</BubbleText>
			</Message.Bubble>
		</Message.Root>,
	);
	const summary = await page.screen.findByText("Checks");
	await page.user.click(summary);
	await page.screen.findByRole("button", { name: "Show more" });
	assert.ok(summary.isConnected);
	assert.equal(summary.closest("details")?.open, true);
});
