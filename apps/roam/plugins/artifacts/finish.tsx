// Explicit session-removal confirmation control rendered at the end of artifacts cleanup.

import type { SessionId } from "@earendil-works/pi-roam/v1";
import { SessionWorkspace } from "@earendil-works/pi-roam/v1/sessions";
import { useAction, useLinks, useMe, useMessages, useWorkspace } from "@earendil-works/pi-roam/v1/web";
import { useEffect, useRef, useState } from "react";
import { storageKey } from "./local.tsx";
import { strings } from "./strings.ts";

const infoFields = ["info"] as const;
const empty = [] as const;

// Explicit separate operation. Never call it from a cleanup callback, close or unload.
export function Finish({ session, left }: { session: SessionId; left: number }) {
	const { t } = useMessages(strings);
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
	const phrase = t("phrase", session.slice(-6));
	const target = info.parent;
	return (
		<div className="ba-finish">
			{!opened ? (
				<button type="button" onClick={() => open(true)}>
					{t("continueDelete")}
				</button>
			) : (
				<>
					<strong>{t("deleteQuestion", info.name || session)}</strong>
					<p>{t("deleteNote", left)}</p>
					<label>
						{t("typePhrase", phrase)}
						<input
							aria-label={t("confirmDelete")}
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
							{t("cancel")}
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
									if (res.kind === "failed") fail(t("verifyDeletion"));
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
							{t("delete")}
						</button>
					</footer>
					{err && <div role="alert">{err}</div>}
				</>
			)}
		</div>
	);
}
