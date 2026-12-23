// Desktop viewer of session-owned terminals. Closing the pane releases the viewer, never the job.
import { readFile } from "node:fs/promises";
import type { Context } from "@earendil-works/chord/context";
import { type Host, type PiRoamPrincipal, type SessionId, until } from "@earendil-works/pi-roam/v1";
import type { Location } from "@earendil-works/pi-roam/v1/harness";
import { Ghostty, type VtTerminal } from "../plugins/terminals/ghostty.ts";
import { attachPath, Terminals } from "../plugins/terminals/own.ts";
import { captureScreen } from "../plugins/terminals/screen-capture.ts";
import type { ServerMessage } from "../plugins/terminals/socket-protocol.ts";

type Command = { op: string; terminal?: string; text?: string; cols?: number; rows?: number };
let decoder: Promise<Ghostty> | undefined;
export function terminalPane(
	client: Host<PiRoamPrincipal>,
	ctx: Context,
	origin: string,
	emit: (e: Record<string, unknown>) => void,
) {
	let live:
		| { socket: WebSocket; session: SessionId; id: string; vt?: VtTerminal; timer?: ReturnType<typeof setTimeout> }
		| undefined;
	function detach() {
		const prev = live;
		live = undefined;
		if (!prev) return;
		clearTimeout(prev.timer);
		prev.vt?.free();
		prev.socket.close();
	}
	async function command(session: SessionId, location: Location | null, cmd: Command) {
		const cols = Math.min(400, Math.max(16, Math.floor(cmd.cols ?? 80)));
		const rows = Math.min(200, Math.max(4, Math.floor(cmd.rows ?? 24)));
		if (cmd.op === "detach") {
			detach();
			return;
		}
		if (cmd.op === "keys" || cmd.op === "paste") {
			if (
				!live ||
				live.session !== session ||
				live.id !== cmd.terminal ||
				live.socket.readyState !== WebSocket.OPEN ||
				!live.vt ||
				!cmd.text
			)
				throw new Error("not attached");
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
						name: (r.name || `终端 ${r.number}`) + (r.run.kind === "ended" ? "（已结束）" : ""),
					})),
				});
			if (cmd.op === "terminals") {
				await list();
				return;
			}
			let target = listed.rows.find((r) => r.terminal === cmd.terminal)?.terminal;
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
				if (live?.id === terminal) detach();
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
			if (cmd.op !== "attachterm" && cmd.op !== "startterm") throw new Error("command");
			decoder ??= readFile(new URL("../plugins/terminals/vendor/ghostty/ghostty-vt.wasm", import.meta.url)).then(
				(bytes) => Ghostty.load(bytes),
			);
			const ghostty = await decoder;
			const { url } = await terms.attach({ terminal }, scope);
			const targetUrl = new URL(url, origin);
			if (!origin || targetUrl.origin !== origin || targetUrl.pathname !== attachPath(session, terminal))
				throw new Error("address");
			targetUrl.protocol = "ws:";
			detach();
			const socket = new WebSocket(targetUrl);
			socket.binaryType = "arraybuffer";
			const conn: NonNullable<typeof live> = { socket, session, id: terminal };
			live = conn;
			let ended = false;
			const draw = () => {
				if (live !== conn || !conn.vt) return;
				conn.timer = undefined;
				const vt = conn.vt;
				const text = captureScreen(vt, 300);
				const frame = vt.frame(true);
				const cursor = frame.cursor;
				const bar = vt.scrollbar();
				const offset = Math.min(300, Math.max(0, bar.total - bar.length));
				const line = cursor ? frame.changed[cursor.y] : undefined;
				const prefix = line?.cells
					.slice(0, cursor?.x)
					.filter((c) => c.width !== 0)
					.map((c) => c.text || " ")
					.join("");
				emit({
					event: "screen",
					id: session,
					terminal,
					text,
					row: cursor ? offset + cursor.y : -1,
					column: prefix?.length ?? 0,
					ended,
				});
			};
			socket.onmessage = (e) => {
				if (live !== conn) return;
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
				if (live !== conn) return;
				clearTimeout(conn.timer);
				draw();
				detach();
				emit({ event: "detached", id: session, terminal, ended });
			};
			emit({ event: "attached", id: session, terminal });
		}, ctx);
	}
	return { command, detach };
}
