// Desktop viewer of session-owned terminals. Closing the pane releases the viewer, never the job.
import { readFile } from "node:fs/promises";
import type { Context } from "@earendil-works/chord/context";
import { type Host, type PiRoamPrincipal, type SessionId, until } from "@earendil-works/pi-roam/v1";
import type { Location } from "@earendil-works/pi-roam/v1/harness";
import { Ghostty, INVISIBLE, type VtTerminal } from "../plugins/terminals/ghostty.ts";
import { attachPath, Terminals } from "../plugins/terminals/own.ts";
import type { ServerMessage } from "../plugins/terminals/socket-protocol.ts";

type Command = { op: string; terminal?: string; text?: string; cols?: number; rows?: number };
// Runs use UTF-16 offsets because the macOS text system reads NSRange, not terminal columns.
export function desktopFrame(vt: VtTerminal) {
	const bar = vt.scrollbar();
	const offset = Math.min(300, Math.max(0, bar.total - bar.length));
	const first = bar.total - bar.length - offset;
	vt.scroll("bottom");
	vt.scroll(-offset);
	let text = "";
	const runs: number[][] = [];
	let next = first,
		row = -1,
		column = 0;
	for (;;) {
		const shown = vt.scrollbar();
		const frame = vt.frame(true);
		for (const line of frame.changed.slice(next - shown.offset)) {
			if (next !== first) text += "\n";
			const cursor = frame.cursor?.y === line.y ? frame.cursor.x : -1;
			const start = text.length;
			let end = line.cells.length;
			while (end > 0 && end > cursor) {
				const cell = line.cells[end - 1];
				if (cell.flags || cell.bg !== -1 || cell.width === 0 || (cell.text && cell.text !== " ")) break;
				end--;
			}
			for (let i = 0; i < end; i++) {
				const c = line.cells[i];
				if (cursor === i) column = text.length - start;
				if (!c.width) continue;
				const at = text.length;
				text += c.flags & INVISIBLE ? " ".repeat(c.width) : c.text || " ";
				if (c.fg < 0 && c.bg < 0 && !c.flags) continue;
				const last = runs.at(-1);
				if (last && last[0] + last[1] === at && last[2] === c.fg && last[3] === c.bg && last[4] === c.flags)
					last[1] += text.length - at;
				else runs.push([at, text.length - at, c.fg, c.bg, c.flags]);
			}
			if (cursor >= 0) {
				row = next - first;
				if (cursor >= end) column = text.length - start;
			}
			next++;
		}
		if (shown.offset + shown.length >= shown.total || !shown.length) break;
		vt.scroll(shown.length);
	}
	vt.scroll("bottom");
	return {
		text,
		row,
		column,
		style: JSON.stringify({ runs, offset, mouse: vt.mouseTracking(), arrows: vt.alternateScreen() && vt.mode(1007) }),
	};
}
export function pointerBytes(vt: VtTerminal, data: string) {
	const [action, button, x, y, width, height, ctrl, alt, count] = JSON.parse(data);
	if (
		!["press", "release", "motion"].includes(action) ||
		!["left", "middle", "right", "wheelUp", "wheelDown", "none"].includes(button) ||
		![x, y, width, height, count].every(Number.isSafeInteger) ||
		width < 1 ||
		height < 1 ||
		width > 200 ||
		height > 300 ||
		count < 1 ||
		count > 10
	)
		throw new Error("pointer");
	const wheel = button === "wheelUp" || button === "wheelDown";
	const packets: Uint8Array[] = [];
	for (let n = 0; n < (wheel ? count : 1); n++) {
		if (vt.mouseTracking()) {
			const bytes = vt.encodeMouse({
				action,
				button: button === "none" ? undefined : button,
				x: (Math.min(vt.cols - 1, Math.max(0, x)) + 0.5) * width,
				y: (Math.min(vt.rows - 1, Math.max(0, y)) + 0.5) * height,
				width: vt.cols * width,
				height: vt.rows * height,
				cellWidth: width,
				cellHeight: height,
				ctrl: !!ctrl,
				alt: !!alt,
				shift: false,
			});
			if (bytes) packets.push(bytes);
		} else if (wheel && vt.alternateScreen() && vt.mode(1007)) {
			packets.push(new TextEncoder().encode(`\x1b${vt.mode(1) ? "O" : "["}${button === "wheelUp" ? "A" : "B"}`));
		}
	}
	return packets;
}
let decoder: Promise<Ghostty> | undefined;
export function terminalEngine() {
	decoder ??= readFile(new URL("../plugins/terminals/vendor/ghostty/ghostty-vt.wasm", import.meta.url)).then((bytes) =>
		Ghostty.load(bytes),
	);
	return decoder;
}
export function terminalPane(
	client: Host<PiRoamPrincipal>,
	ctx: Context,
	origin: string,
	emit: (e: Record<string, unknown>) => void,
) {
	type Viewer = {
		socket: WebSocket;
		session: SessionId;
		id: string;
		vt?: VtTerminal;
		timer?: ReturnType<typeof setTimeout>;
		wheel?: ReturnType<typeof setTimeout>;
	};
	const viewers = new Map<string, Viewer>();
	function detach(id?: string) {
		if (id === undefined) {
			for (const key of viewers.keys()) detach(key);
			return;
		}
		const prev = viewers.get(id);
		if (!prev) return;
		viewers.delete(id);
		clearTimeout(prev.timer);
		clearTimeout(prev.wheel);
		prev.vt?.free();
		prev.socket.close();
	}
	async function command(session: SessionId, location: Location | null, cmd: Command) {
		const live = cmd.terminal ? viewers.get(cmd.terminal) : undefined;
		const cols = Math.min(400, Math.max(16, Math.floor(cmd.cols ?? 80)));
		const rows = Math.min(200, Math.max(4, Math.floor(cmd.rows ?? 24)));
		if (cmd.op === "detach") {
			detach(cmd.terminal);
			return;
		}
		if (cmd.op === "pointer" || cmd.op === "keys" || cmd.op === "paste") {
			if (
				!live ||
				live.session !== session ||
				live.id !== cmd.terminal ||
				live.socket.readyState !== WebSocket.OPEN ||
				!live.vt ||
				!cmd.text
			)
				throw new Error("not attached");
			if (cmd.op === "pointer") {
				const vt = live.vt;
				const packets = pointerBytes(vt, cmd.text);
				const mouse = vt.mouseTracking();
				const send = () => {
					if (viewers.get(live.id) !== live || live.vt !== vt || live.socket.readyState !== WebSocket.OPEN) return;
					if (mouse ? !vt.mouseTracking() : !vt.alternateScreen() || !vt.mode(1007) || vt.mouseTracking()) return;
					const packet = packets.shift();
					if (packet) live.socket.send(new Uint8Array(packet));
					// A full-screen program may return to the shell on the first scroll step.
					if (packets.length) live.wheel = setTimeout(send, 16);
				};
				if (packets.length > 1) clearTimeout(live.wheel);
				send();
				return;
			}
			let text = cmd.text;
			if (cmd.op === "paste") {
				text = text.replaceAll("\x1b", "").replaceAll("\x00", "");
				if (live.vt.mode(2004)) text = `\x1b[200~${text}\x1b[201~`;
				else if (/[\r\n]/.test(text)) throw new Error("unsafe paste");
			}
			live.socket.send(new TextEncoder().encode(text));
			return;
		}
		await client.root(async (scope) => {
			const terms = await scope.get(Terminals, { session });
			const listed = await until(terms.terminals, () => true, scope);
			const list = async () =>
				emit({
					event: "terminals",
					id: session,
					items: (await until(terms.terminals, () => true, scope)).rows.map((r) => ({
						id: r.terminal,
						name: r.name || `终端 ${r.number}`,
						ended: r.run.kind === "ended",
					})),
				});
			if (cmd.op === "terminals") {
				await list();
				return;
			}
			const previous = listed.rows.find((r) => r.terminal === cmd.terminal);
			let target = previous?.terminal;
			if (cmd.op === "restartterm") {
				if (!previous || previous.run.kind !== "ended") throw new Error("not exited");
				target = (await terms.open({ at: previous.location, size: { cols, rows } }, scope)).terminal;
				await terms.close({ terminal: previous.terminal }, scope);
				detach(previous.terminal);
			}
			if (cmd.op === "startterm") {
				if (!location) throw new Error("no location");
				target = (await terms.open({ at: location, size: { cols, rows } }, scope)).terminal;
			}
			if (!target) throw new Error("stale terminal");
			const terminal = target;
			if (cmd.op === "endterm" || cmd.op === "forceend") {
				const result = await terms.close({ terminal, force: cmd.op === "forceend" }, scope);
				if (result.kind === "busy") {
					emit({ event: "job", id: session, terminal, program: result.program });
					return;
				}
				detach(terminal);
				await list();
				return;
			}
			if (cmd.op === "resize") {
				if (live?.session === session && live.id === terminal)
					await terms.resize({ terminal, cols, rows, by: { kind: "fit" } }, scope);
				return;
			}
			if (cmd.op === "renameterm" && cmd.text) {
				await terms.rename({ terminal, name: cmd.text }, scope);
				await list();
				return;
			}
			if (cmd.op !== "attachterm" && cmd.op !== "startterm" && cmd.op !== "restartterm") throw new Error("command");
			const ghostty = await terminalEngine();
			const { url } = await terms.attach({ terminal }, scope);
			const targetUrl = new URL(url, origin);
			if (!origin || targetUrl.origin !== origin || targetUrl.pathname !== attachPath(session, terminal))
				throw new Error("address");
			targetUrl.protocol = "ws:";
			detach(terminal);
			const socket = new WebSocket(targetUrl);
			socket.binaryType = "arraybuffer";
			const conn: Viewer = { socket, session, id: terminal };
			viewers.set(terminal, conn);
			let ended = false;
			const draw = () => {
				if (viewers.get(terminal) !== conn || !conn.vt) return;
				conn.timer = undefined;
				emit({ event: "screen", id: session, terminal, ...desktopFrame(conn.vt), ended });
			};
			socket.onmessage = (e) => {
				if (viewers.get(terminal) !== conn) return;
				try {
					if (typeof e.data === "string") {
						const msg = JSON.parse(e.data) as ServerMessage;
						if (msg.type === "snapshot") {
							conn.vt?.free();
							conn.vt = ghostty.terminal({ cols: msg.cols, rows: msg.rows, scrollback: 1000 });
						} else if (msg.type === "size") conn.vt?.resize(msg.cols, msg.rows);
						else if (msg.type === "ended") ended = true;
						else return;
					} else {
						const bytes = new Uint8Array(e.data as ArrayBuffer);
						conn.vt?.write(bytes);
						socket.send(JSON.stringify({ type: "ack", bytes: bytes.byteLength }));
					}
					conn.timer ??= setTimeout(draw, 25);
				} catch {
					socket.close();
				}
			};
			socket.onclose = () => {
				if (viewers.get(terminal) !== conn) return;
				clearTimeout(conn.timer);
				draw();
				detach(terminal);
				emit({ event: "detached", id: session, terminal, ended });
			};
			emit({
				event: "attached",
				id: session,
				terminal,
				name: cmd.op === "attachterm" ? previous?.name || "" : "",
				folder: (cmd.op === "startterm" ? location : previous?.location)?.folder ?? "~",
				replaces: cmd.op === "restartterm" ? previous?.terminal : undefined,
			});
			await list();
		}, ctx);
	}
	return { command, detach };
}
