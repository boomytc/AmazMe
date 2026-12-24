// Timeline, edit-and-resend, rewind confirmation, and toast UI overlays for pi.rewind.

import { useMessages } from "@earendil-works/pi-roam/v1/web";
import { useEffect, useRef, useState } from "react";
import type { RestorePreview, TurnInfo } from "./contract.ts";
import {
	checkpointFor,
	getRewindState,
	openRewindDialog,
	type RewindActions,
	showRewindToast,
	useRewindState,
} from "./store.ts";
import { strings } from "./strings.ts";

function usePreview(actions: RewindActions | null, checkpointId?: string) {
	const { t } = useMessages(strings);
	const [result, setResult] = useState<RestorePreview | { checkpointId: string; error: string }>();
	useEffect(() => {
		setResult(undefined);
		if (!checkpointId || !actions) return;
		let alive = true;
		void actions
			.previewRestore(checkpointId)
			.then((res) => {
				if (res.checkpointId !== checkpointId || !res.currentTree) throw new Error(t("verifyFailed"));
				if (alive) setResult(res);
			})
			.catch((err: unknown) => {
				if (alive) setResult({ checkpointId, error: err instanceof Error ? err.message : t("previewFailed") });
			});
		return () => {
			alive = false;
		};
	}, [actions, checkpointId, t]);
	return result?.checkpointId === checkpointId ? result : undefined;
}

function CheckpointPreviewBox({ result }: { result: ReturnType<typeof usePreview> }) {
	const { t } = useMessages(strings);
	if (!result) return <div className="pi-rewind-note">{t("calculating")}</div>;
	if ("error" in result) return <div className="pi-rewind-err">{result.error}</div>;
	const preview = result;
	if (preview.clean) {
		return <div className="pi-rewind-note">{t("clean")}</div>;
	}
	return (
		<div className="pi-rewind-diff-list">
			{preview.files.map((f) => (
				<div className="pi-rewind-diff-row" key={f.path}>
					<span className="pi-rewind-diff-path" title={f.path}>
						{f.path}
					</span>
					<span className="pi-rewind-diff-stat">
						{f.status === "deleted" ? (
							<span className="pi-rewind-stat-del">{t("removeNew")}</span>
						) : f.status === "added" ? (
							<span className="pi-rewind-stat-add">{t("restoreDeleted")}</span>
						) : (
							<span className="pi-rewind-stat-mod">{t("restore")}</span>
						)}
						{f.added > 0 ? <span className="pi-rewind-stat-add">+{f.added}</span> : null}
						{f.deleted > 0 ? <span className="pi-rewind-stat-del">-{f.deleted}</span> : null}
					</span>
				</div>
			))}
		</div>
	);
}

function TurnModal({ turn, edit }: { turn: TurnInfo; edit: boolean }) {
	const { t } = useMessages(strings);
	const { actions, busyText, snapshot, canConfigure, canStop, canSend, dialog } = useRewindState();
	const [text, setText] = useState(turn.text);
	const [fillComposer, setFillComposer] = useState(true);
	const [withFiles, setWithFiles] = useState(false);
	const [error, setError] = useState<string | null>(null);
	const areaRef = useRef<HTMLTextAreaElement>(null);

	useEffect(() => {
		const el = areaRef.current;
		if (el) {
			el.focus();
			el.setSelectionRange(el.value.length, el.value.length);
		}
	}, []);

	const checkpoint = checkpointFor(snapshot, turn.index);
	const diff = usePreview(actions, withFiles ? checkpoint?.id : undefined);
	const preview = diff && !("error" in diff) ? diff : undefined;
	const blocked =
		!!busyText ||
		!actions ||
		!canConfigure ||
		!snapshot ||
		(snapshot.busy && !canStop) ||
		(withFiles && (!preview || snapshot.busy)) ||
		(edit && (!canSend || !text.trim()));
	const submit = async () => {
		if (blocked) return;
		setError(null);
		try {
			if (edit) await actions.editAndResend(turn, text.trim(), preview);
			else await actions.rewindTo(turn, fillComposer, preview);
			if (getRewindState().dialog === dialog) openRewindDialog(null);
		} catch (err) {
			setError(err instanceof Error ? err.message : edit ? t("editFailed") : t("failed"));
		}
	};
	const warning = withFiles && checkpoint && (
		<>
			<CheckpointPreviewBox result={diff} />
			<div className="pi-rewind-warn" style={{ marginTop: 8 }}>
				{edit && (
					<>
						{t("folder", checkpoint.folder)}
						<br />
					</>
				)}
				{t("scope")}
			</div>
		</>
	);
	return (
		<>
			<div className="pi-rewind-body">
				{!edit && <div className="pi-rewind-quote">{turn.text || t("attachment")}</div>}
				<div className="pi-rewind-note">{edit ? t("saved") : t("rewindNote")}</div>
				{snapshot?.busy && (
					<div className="pi-rewind-warn">{!canStop ? t("wait") : edit ? t("stopFirst") : t("running")}</div>
				)}
				{edit ? (
					<>
						{!canSend && <div className="pi-rewind-err">{t("sendDenied")}</div>}
						{turn.hasAttachments ? <div className="pi-rewind-warn">{t("attachments")}</div> : null}
						<textarea
							ref={areaRef}
							className="pi-rewind-textarea"
							value={text}
							disabled={!!busyText}
							onChange={(e) => setText(e.target.value)}
							onKeyDown={(e) => {
								if (e.nativeEvent.isComposing || e.keyCode === 229) return;
								if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
									e.preventDefault();
									void submit();
								}
							}}
						/>
					</>
				) : turn.text ? (
					<label className="pi-rewind-check">
						<input
							type="checkbox"
							checked={fillComposer}
							disabled={!!busyText}
							onChange={(e) => setFillComposer(e.target.checked)}
						/>
						<span>{t("prefill")}</span>
					</label>
				) : null}
				{checkpoint ? (
					edit ? (
						<div>
							<label className="pi-rewind-check">
								<input
									type="checkbox"
									checked={withFiles}
									disabled={!!busyText}
									onChange={(e) => setWithFiles(e.target.checked)}
								/>
								<span>{t("includeFiles")}</span>
							</label>
							{warning}
						</div>
					) : (
						<div className="pi-rewind-radio-group">
							<label className="pi-rewind-radio-card" data-selected={!withFiles ? "" : undefined}>
								<input
									type="radio"
									name="rewind-scope"
									checked={!withFiles}
									disabled={!!busyText}
									onChange={() => setWithFiles(false)}
								/>
								<div>
									<div className="pi-rewind-radio-title">{t("chatOnly")}</div>
									<div className="pi-rewind-radio-desc">{t("keepFiles")}</div>
								</div>
							</label>
							<label className="pi-rewind-radio-card" data-selected={withFiles ? "" : undefined}>
								<input
									type="radio"
									name="rewind-scope"
									checked={withFiles}
									disabled={!!busyText}
									onChange={() => setWithFiles(true)}
								/>
								<div style={{ flex: 1, minWidth: 0 }}>
									<div className="pi-rewind-radio-title">{t("withFiles")}</div>
									<div className="pi-rewind-radio-desc">{t("folder", checkpoint.folder)}</div>
									{warning}
								</div>
							</label>
						</div>
					)
				) : (
					!edit && <div className="pi-rewind-note">{snapshot?.gitRepo ? t("noSnapshot") : t("noGit")}</div>
				)}
				{error ? <div className="pi-rewind-err">{error}</div> : null}
			</div>
			<div className="pi-rewind-footer">
				<button
					type="button"
					className="pi-rewind-btn"
					disabled={!!busyText}
					onClick={() => openRewindDialog(null)}
				>
					{t("cancel")}
				</button>
				<button
					type="button"
					className="pi-rewind-btn"
					data-primary={edit || !withFiles ? "" : undefined}
					data-danger={!edit && withFiles ? "" : undefined}
					disabled={blocked}
					onClick={() => void submit()}
				>
					{busyText ?? (edit ? t("send") : withFiles ? t("confirmFiles") : t("confirm"))}
				</button>
			</div>
		</>
	);
}

function TimelineModal({ initialTab }: { readonly initialTab: "turns" | "branches" }) {
	const { t } = useMessages(strings);
	const { snapshot, conversation, actions, busyText, canConfigure } = useRewindState();
	const [tab, setTab] = useState<"turns" | "branches">(initialTab);

	return (
		<>
			<div className="pi-rewind-tabs">
				<button
					type="button"
					className="pi-rewind-tab"
					data-active={tab === "turns" ? "" : undefined}
					onClick={() => setTab("turns")}
				>
					{t("turns", snapshot?.turns.length ?? 0)}
				</button>
				<button
					type="button"
					className="pi-rewind-tab"
					data-active={tab === "branches" ? "" : undefined}
					onClick={() => setTab("branches")}
				>
					{snapshot?.branches.length ? t("versions", snapshot.branches.length) : t("loading")}
				</button>
			</div>
			<div className="pi-rewind-body">
				{!snapshot || (tab === "branches" && !snapshot.branches.length) ? (
					<div className="pi-rewind-note">{t("loading")}</div>
				) : tab === "turns" ? (
					snapshot.turns.length === 0 ? (
						<div className="pi-rewind-note">{t("empty")}</div>
					) : (
						<div className="pi-rewind-list">
							{snapshot.turns.map((turn) => (
								<div className="pi-rewind-list-item" key={turn.userEntryId}>
									<div className="pi-rewind-list-main">
										<div className="pi-rewind-list-title">
											#{turn.index + 1} {turn.text.replace(/\s+/g, " ") || t("fileMessage")}
											{turn.checkpoint ? (
												<span className="pi-rewind-badge" data-git="">
													{t("snapshot")}
												</span>
											) : null}
											{turn.forkGroup ? (
												<span className="pi-rewind-badge">
													{t("version", turn.forkGroup.index + 1, turn.forkGroup.total)}
												</span>
											) : null}
										</div>
										{turn.answerPreview ? (
											<div className="pi-rewind-list-sub">{t("reply", turn.answerPreview)}</div>
										) : null}
									</div>
									{canConfigure ? (
										<div className="pi-rewind-list-actions">
											<button
												type="button"
												className="pi-rewind-icon-btn"
												disabled={!!busyText}
												onClick={() => openRewindDialog({ kind: "edit", turn })}
											>
												{t("edit")}
											</button>
											<button
												type="button"
												className="pi-rewind-icon-btn"
												disabled={!!busyText}
												onClick={() =>
													openRewindDialog({
														kind: "rewind",
														turn,
													})
												}
											>
												{t("back")}
											</button>
										</div>
									) : null}
								</div>
							))}
						</div>
					)
				) : (
					<div className="pi-rewind-list">
						{snapshot.branches.map((br, idx) => {
							const isCurrent = br.conversation === conversation;
							return (
								<div
									className="pi-rewind-list-item"
									data-current={isCurrent ? "" : undefined}
									key={br.conversation}
								>
									<div className="pi-rewind-list-main">
										<div className="pi-rewind-list-title">
											{t("branchTitle", idx + 1, br.turnCount)}
											{isCurrent ? <span className="pi-rewind-badge">{t("current")}</span> : null}
										</div>
										<div className="pi-rewind-list-sub">{t("first", br.firstDiffPreview)}</div>
										{br.lastPreview !== br.firstDiffPreview ? (
											<div className="pi-rewind-list-sub">{t("last", br.lastPreview)}</div>
										) : null}
									</div>
									{canConfigure && !isCurrent ? (
										<div className="pi-rewind-list-actions">
											<button
												type="button"
												className="pi-rewind-btn"
												disabled={!!busyText}
												onClick={() => {
													void actions?.switchBranch(br.conversation);
												}}
											>
												{t("switch")}
											</button>
										</div>
									) : null}
								</div>
							);
						})}
					</div>
				)}
			</div>
			<div className="pi-rewind-footer">
				{snapshot?.hasUndoBackup && canConfigure ? (
					<button
						type="button"
						className="pi-rewind-btn"
						style={{ marginRight: "auto" }}
						disabled={!!busyText}
						onClick={() => {
							void actions?.undoFileRestore();
						}}
					>
						{t("undoLast")}
					</button>
				) : null}
				<span className="pi-rewind-note" style={{ marginRight: "auto" }}>
					{t("shortcut")}
				</span>
				<button type="button" className="pi-rewind-btn" onClick={() => openRewindDialog(null)}>
					{t("close")}
				</button>
			</div>
		</>
	);
}

export function RewindOverlayRoot() {
	const { t } = useMessages(strings);
	const { dialog, toast, busyText, actions, session, conversation } = useRewindState();

	useEffect(() => {
		if (!dialog) return;
		const onKey = (e: KeyboardEvent) => {
			if (e.isComposing || e.keyCode === 229) return;
			if (e.key === "Escape" && !busyText) {
				e.preventDefault();
				openRewindDialog(null);
			}
		};
		window.addEventListener("keydown", onKey, true);
		return () => window.removeEventListener("keydown", onKey, true);
	}, [dialog, busyText]);

	return (
		<>
			{dialog ? (
				// biome-ignore lint/a11y/noStaticElementInteractions: backdrop dismisses dialog on click
				// biome-ignore lint/a11y/useKeyWithClickEvents: Escape is handled by window keydown listener
				<div
					key={JSON.stringify([
						session,
						conversation,
						dialog.kind,
						dialog.kind !== "timeline" && dialog.turn.userEntryId,
					])}
					className="pi-rewind-backdrop"
					onClick={(e) => {
						if (e.target === e.currentTarget && !busyText) openRewindDialog(null);
					}}
				>
					<div
						className="pi-rewind-dialog"
						role="dialog"
						aria-modal="true"
						aria-label={
							dialog.kind === "timeline" ? t("title") : dialog.kind === "edit" ? t("editResend") : t("rewind")
						}
					>
						<div className="pi-rewind-header">
							<h3 className="pi-rewind-title">
								{dialog.kind === "timeline"
									? t("title")
									: dialog.kind === "edit"
										? t("editTurn", dialog.turn.index + 1)
										: t("rewindTurn", dialog.turn.index + 1)}
							</h3>
							<button
								type="button"
								className="pi-rewind-close"
								disabled={!!busyText}
								onClick={() => openRewindDialog(null)}
								aria-label={t("close")}
							>
								×
							</button>
						</div>
						{dialog.kind === "timeline" ? (
							<TimelineModal initialTab={dialog.tab} />
						) : (
							<TurnModal turn={dialog.turn} edit={dialog.kind === "edit"} />
						)}
					</div>
				</div>
			) : null}
			{toast ? (
				<output className="pi-rewind-toast" data-error={toast.isError ? "" : undefined}>
					<span>{toast.text}</span>
					{toast.canUndoFiles ? (
						<button type="button" className="pi-rewind-btn" onClick={() => void actions?.undoFileRestore()}>
							{t("undo")}
						</button>
					) : null}
					<button
						type="button"
						className="pi-rewind-close"
						onClick={() => showRewindToast(null)}
						aria-label={t("closeNotice")}
					>
						×
					</button>
				</output>
			) : null}
		</>
	);
}
