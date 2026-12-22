// Explicit session-removal confirmation control rendered at the end of artifacts cleanup.

import type { SessionId } from "@earendil-works/pi-roam/v1";
import { SessionWorkspace } from "@earendil-works/pi-roam/v1/sessions";
import { useAction, useLinks, useMe, useWorkspace } from "@earendil-works/pi-roam/v1/web";
import { useEffect, useRef, useState } from "react";
import { storageKey } from "./local.tsx";

const infoFields = ["info"] as const;
const empty = [] as const;

// Explicit separate operation. Never call it from a cleanup callback, close or unload.
export function Finish({ session, left }: { session: SessionId; left: number }) {
	const me = useMe();
	const links = useLinks();
	const workspace = useWorkspace(session, infoFields);
	const info = workspace.kind === "ready" ? workspace.held.data.info : undefined;
	const parent = useWorkspace(info?.parent ?? undefined, empty);
	const move = parent.kind === "ready" ? parent.held.can.move : undefined;
	const removeAction = useAction(move);
	const [text, input] = useState("");
	const [opened, open] = useState(false);
	const [busy, setBusy] = useState(false);
	const [err, fail] = useState("");
	const current = useRef(true);
	useEffect(() => {
		current.current = true;
		return () => {
			current.current = false;
		};
	}, []);
	if (!move || !info?.present || info.kind !== SessionWorkspace.name || !info.parent || me?.kind !== "person")
		return null;
	const phrase = `删除 ${session.slice(-6)}`;
	const target = info.parent;
	return (
		<div className="ba-finish">
			{!opened ? (
				<button type="button" onClick={() => open(true)}>
					继续删除会话…
				</button>
			) : (
				<>
					<strong>永久删除「{info.name || session}」？</strong>
					<p>
						此操作影响所有成员，聊天、内部产物和会话登记均不可恢复。剩余 {left}{" "}
						条交付对应的磁盘文件及其他工作区文件不会删除。已移入废纸篓的文件不会自动还原。
					</p>
					<label>
						输入「{phrase}」确认
						<input
							aria-label="确认删除会话"
							value={text}
							disabled={busy}
							onChange={(e) => input(e.target.value)}
						/>
					</label>
					<footer>
						<button
							type="button"
							disabled={busy}
							onClick={() => {
								input("");
								open(false);
								fail("");
							}}
						>
							取消
						</button>
						<button
							type="button"
							disabled={busy || text !== phrase}
							onClick={async () => {
								if (text !== phrase || busy) return;
								setBusy(true);
								fail("");
								const res = await removeAction.run((context) =>
									move.removeWorkspace({ workspace: session }, context),
								);
								if (res.kind !== "done") {
									if (res.kind === "failed") fail("无法确认删除结果，请刷新会话列表核实。");
									input("");
									setBusy(false);
									return;
								}
								try {
									localStorage.removeItem(storageKey(session, me.person));
								} catch {
									// Local site storage may be disabled.
								}
								if (current.current) links.open({ kind: "workspace", workspace: target });
							}}
						>
							永久删除会话
						</button>
					</footer>
					{err && <div role="alert">{err}</div>}
				</>
			)}
		</div>
	);
}
