// Timeline, edit-and-resend, rewind confirmation, and toast UI overlays for pi.rewind.

import { useMessages } from "@earendil-works/pi-roam/v1/web";
import { useEffect, useRef, useState } from "react";
import type { RestorePreview, TurnInfo } from "./contract.ts";
import { getRewindState, openRewindDialog, showRewindToast, useRewindState } from "./store.ts";
import { strings } from "./strings.ts";

function usePreview(checkpointId?: string) {
	const { t } = useMessages(strings);
	const { actions } = useRewindState();
	const [loading, setLoading] = useState(true);
	const [preview, setPreview] = useState<RestorePreview | null>(null);
	const [error, setError] = useState<string | null>(null);

	useEffect(() => {
		let alive = true;
		setPreview(null);
		if (!checkpointId || !actions) return;
		setLoading(true);
		setError(null);
		void actions
			.previewRestore(checkpointId)
			.then((res) => {
				if (res.checkpointId !== checkpointId || !res.currentTree) throw new Error(t("verifyFailed"));
				if (alive) setPreview(res);
			})
			.catch((err: unknown) => {
				if (alive) setError(err instanceof Error ? err.message : t("previewFailed"));
			})
			.finally(() => {
				if (alive) setLoading(false);
			});
		return () => {
			alive = false;
		};
	}, [actions, checkpointId, t]);

	return {
		loading,
		error,
		preview: preview?.checkpointId === checkpointId ? preview : null,
	};
}

function CheckpointPreviewBox({ loading, error, preview }: ReturnType<typeof usePreview>) {
	const { t } = useMessages(strings);
	if (loading) return <div className="pi-rewind-note">{t("calculating")}</div>;
	if (error) return <div className="pi-rewind-err">{error}</div>;
	if (!preview) return null;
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

function EditModal({ turn }: { readonly turn: TurnInfo }) {
	const { t } = useMessages(strings);
	const { actions, busyText, snapshot, canConfigure, canStop, canSend, dialog } = useRewindState();
	const [text, setText] = useState(turn.text);
	const [restoreFiles, setRestoreFiles] = useState(false);
	const editCheckpoint = snapshot?.turns.slice(turn.index).find((t) => t.checkpoint || t.fileBarrier)?.checkpoint;
	const [error, setError] = useState<string | null>(null);
	const areaRef = useRef<HTMLTextAreaElement>(null);

	useEffect(() => {
		const el = areaRef.current;
		if (el) {
			el.focus();
			el.setSelectionRange(el.value.length, el.value.length);
		}
	}, []);

	const diff = usePreview(restoreFiles ? editCheckpoint?.id : undefined);
	const blocked =
		!canConfigure ||
		!snapshot ||
		(snapshot.busy && !canStop) ||
		(restoreFiles && (!diff.preview || snapshot.busy)) ||
		!canSend;
	const submit = async () => {
		if (blocked) return;
		const trimmed = text.trim();
		if (!trimmed || !actions || busyText) return;
		setError(null);
		try {
			await actions.editAndResend(turn, trimmed, restoreFiles ? (diff.preview ?? undefined) : undefined);
			if (getRewindState().dialog === dialog) openRewindDialog(null);
		} catch (err) {
			setError(err instanceof Error ? err.message : t("editFailed"));
		}
	};

	return (
		// biome-ignore lint/a11y/useKeyWithClickEvents: Escape is handled by window keydown listener
		<div
			className="pi-rewind-dialog"
			role="dialog"
			aria-modal="true"
			aria-label={t("editResend")}
			onClick={(e) => e.stopPropagation()}
		>
			<div className="pi-rewind-header">
				<h3 className="pi-rewind-title">{t("editTurn", turn.index + 1)}</h3>
				<button
					type="button"
					className="pi-rewind-close"
					onClick={() => !busyText && openRewindDialog(null)}
					aria-label={t("close")}
				>
					×
				</button>
			</div>
			<div className="pi-rewind-body">
				<div className="pi-rewind-note">{t("saved")}</div>
				{snapshot?.busy ? <div className="pi-rewind-warn">{canStop ? t("stopFirst") : t("wait")}</div> : null}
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
						if (e.key === "Escape" && !busyText) {
							e.preventDefault();
							openRewindDialog(null);
						} else if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
							e.preventDefault();
							void submit();
						}
					}}
				/>
				{editCheckpoint ? (
					<div>
						<label className="pi-rewind-check">
							<input
								type="checkbox"
								checked={restoreFiles}
								disabled={!!busyText}
								onChange={(e) => setRestoreFiles(e.target.checked)}
							/>
							<span>{t("includeFiles")}</span>
						</label>
						{restoreFiles ? (
							<>
								<CheckpointPreviewBox {...diff} />
								<div className="pi-rewind-warn" style={{ marginTop: 8 }}>
									{t("folder", editCheckpoint.folder)}
									<br />
									{t("scope")}
								</div>
							</>
						) : null}
					</div>
				) : null}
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
					data-primary=""
					disabled={blocked || !!busyText || !text.trim()}
					onClick={() => void submit()}
				>
					{busyText ?? t("send")}
				</button>
			</div>
		</div>
	);
}

function RewindModal({ turn }: { readonly turn: TurnInfo }) {
	const { t } = useMessages(strings);
	const { actions, busyText, snapshot, canConfigure, canStop, dialog } = useRewindState();
	const [fillComposer, setFillComposer] = useState(true);
	const [withFiles, setWithFiles] = useState(false);
	const [error, setError] = useState<string | null>(null);

	const checkpoint = snapshot?.turns.slice(turn.index).find((t) => t.checkpoint || t.fileBarrier)?.checkpoint;
	const diff = usePreview(withFiles ? checkpoint?.id : undefined);
	const blocked =
		!canConfigure || !snapshot || (snapshot.busy && !canStop) || (withFiles && (!diff.preview || snapshot.busy));
	const confirm = async () => {
		if (blocked) return;
		if (!actions || busyText) return;
		setError(null);
		try {
			await actions.rewindTo(turn, fillComposer, withFiles ? (diff.preview ?? undefined) : undefined);
			if (getRewindState().dialog === dialog) openRewindDialog(null);
		} catch (err) {
			setError(err instanceof Error ? err.message : t("failed"));
		}
	};

	return (
		// biome-ignore lint/a11y/useKeyWithClickEvents: Escape is handled by window keydown listener
		<div
			className="pi-rewind-dialog"
			role="dialog"
			aria-modal="true"
			aria-label={t("rewind")}
			onClick={(e) => e.stopPropagation()}
		>
			<div className="pi-rewind-header">
				<h3 className="pi-rewind-title">{t("rewindTurn", turn.index + 1)}</h3>
				<button
					type="button"
					className="pi-rewind-close"
					onClick={() => !busyText && openRewindDialog(null)}
					aria-label={t("close")}
				>
					×
				</button>
			</div>
			<div className="pi-rewind-body">
				<div className="pi-rewind-quote">{turn.text || t("attachment")}</div>
				<div className="pi-rewind-note">{t("rewindNote")}</div>
				{snapshot?.busy ? <div className="pi-rewind-warn">{canStop ? t("running") : t("wait")}</div> : null}
				{turn.text ? (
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
								{withFiles ? (
									<>
										<CheckpointPreviewBox {...diff} />
										<div className="pi-rewind-warn" style={{ marginTop: 8 }}>
											{t("scope")}
										</div>
									</>
								) : null}
							</div>
						</label>
					</div>
				) : (
					<div className="pi-rewind-note">{snapshot?.gitRepo ? t("noSnapshot") : t("noGit")}</div>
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
					data-primary={!withFiles ? "" : undefined}
					data-danger={withFiles ? "" : undefined}
					disabled={blocked || !!busyText}
					onClick={() => void confirm()}
				>
					{busyText ?? (withFiles ? t("confirmFiles") : t("confirm"))}
				</button>
			</div>
		</div>
	);
}

function TimelineModal({ initialTab }: { readonly initialTab: "turns" | "branches" }) {
	const { t } = useMessages(strings);
	const { snapshot, conversation, actions, busyText, canConfigure } = useRewindState();
	const [tab, setTab] = useState<"turns" | "branches">(initialTab);

	return (
		// biome-ignore lint/a11y/useKeyWithClickEvents: Escape is handled by window keydown listener
		<div
			className="pi-rewind-dialog"
			role="dialog"
			aria-modal="true"
			aria-label={t("title")}
			onClick={(e) => e.stopPropagation()}
		>
			<div className="pi-rewind-header">
				<h3 className="pi-rewind-title">{t("title")}</h3>
				<button
					type="button"
					className="pi-rewind-close"
					onClick={() => openRewindDialog(null)}
					aria-label={t("close")}
				>
					×
				</button>
			</div>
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
					{t("versions", snapshot?.branches.length ?? 0)}
				</button>
			</div>
			<div className="pi-rewind-body">
				{!snapshot ? (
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
		</div>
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
					onClick={() => !busyText && openRewindDialog(null)}
				>
					{dialog.kind === "edit" ? (
						<EditModal turn={dialog.turn} />
					) : dialog.kind === "rewind" ? (
						<RewindModal turn={dialog.turn} />
					) : (
						<TimelineModal initialTab={dialog.tab} />
					)}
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
