// Timeline, edit-and-resend, rewind confirmation, and toast UI overlays for pi.rewind.

import { useEffect, useRef, useState } from "react";
import type { RestorePreview, TurnInfo } from "./contract.ts";
import { getRewindState, openRewindDialog, showRewindToast, useRewindState } from "./store.ts";

function usePreview(checkpointId?: string) {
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
				if (res.checkpointId !== checkpointId || !res.currentTree) throw new Error("无法验证快照差异");
				if (alive) setPreview(res);
			})
			.catch((err: unknown) => {
				if (alive) setError(err instanceof Error ? err.message : "无法读取快照差异");
			})
			.finally(() => {
				if (alive) setLoading(false);
			});
		return () => {
			alive = false;
		};
	}, [actions, checkpointId]);

	return {
		loading,
		error,
		preview: preview?.checkpointId === checkpointId ? preview : null,
	};
}

function CheckpointPreviewBox({ loading, error, preview }: ReturnType<typeof usePreview>) {
	if (loading) return <div className="pi-rewind-note">正在计算工作区文件差异…</div>;
	if (error) return <div className="pi-rewind-err">{error}</div>;
	if (!preview) return null;
	if (preview.clean) {
		return <div className="pi-rewind-note">当前工作区文件与该快照一致，无需修改任何文件。</div>;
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
							<span className="pi-rewind-stat-del">移除新建</span>
						) : f.status === "added" ? (
							<span className="pi-rewind-stat-add">恢复删除</span>
						) : (
							<span className="pi-rewind-stat-mod">还原</span>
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
			setError(err instanceof Error ? err.message : "编辑重发失败");
		}
	};

	return (
		// biome-ignore lint/a11y/useKeyWithClickEvents: Escape is handled by window keydown listener
		<div
			className="pi-rewind-dialog"
			role="dialog"
			aria-modal="true"
			aria-label="编辑并重发"
			onClick={(e) => e.stopPropagation()}
		>
			<div className="pi-rewind-header">
				<h3 className="pi-rewind-title">编辑第 {turn.index + 1} 轮消息并重发</h3>
				<button
					type="button"
					className="pi-rewind-close"
					onClick={() => !busyText && openRewindDialog(null)}
					aria-label="关闭"
				>
					×
				</button>
			</div>
			<div className="pi-rewind-body">
				<div className="pi-rewind-note">发送后从此处继续，原对话保存在「历史版本」中。</div>
				{snapshot?.busy ? (
					<div className="pi-rewind-warn">
						{canStop
							? "仅重发会先停止当前运行；若要恢复文件，请先停止并重新预览。"
							: "没有停止权限，请等待运行结束。"}
					</div>
				) : null}
				{!canSend && <div className="pi-rewind-err">没有发送权限</div>}
				{turn.hasAttachments ? (
					<div className="pi-rewind-warn">
						原消息包含图片或 @引用；编辑重发仅提交下方纯文本，原消息及附件仍保留在历史版本中。
					</div>
				) : null}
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
							<span>同时恢复工作区文件到此轮执行前（Git 快照）</span>
						</label>
						{restoreFiles ? (
							<>
								<CheckpointPreviewBox {...diff} />
								<div className="pi-rewind-warn" style={{ marginTop: 8 }}>
									仅还原仓库跟踪及未忽略的文件；外部命令副作用（如 git
									push、依赖安装）无法撤销。恢复前会自动保存当前磁盘备份。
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
					取消
				</button>
				<button
					type="button"
					className="pi-rewind-btn"
					data-primary=""
					disabled={blocked || !!busyText || !text.trim()}
					onClick={() => void submit()}
				>
					{busyText ?? "重新发送 (⌘↵)"}
				</button>
			</div>
		</div>
	);
}

function RewindModal({ turn }: { readonly turn: TurnInfo }) {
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
			setError(err instanceof Error ? err.message : "回退失败");
		}
	};

	return (
		// biome-ignore lint/a11y/useKeyWithClickEvents: Escape is handled by window keydown listener
		<div
			className="pi-rewind-dialog"
			role="dialog"
			aria-modal="true"
			aria-label="回退对话"
			onClick={(e) => e.stopPropagation()}
		>
			<div className="pi-rewind-header">
				<h3 className="pi-rewind-title">回退到第 {turn.index + 1} 轮之前</h3>
				<button
					type="button"
					className="pi-rewind-close"
					onClick={() => !busyText && openRewindDialog(null)}
					aria-label="关闭"
				>
					×
				</button>
			</div>
			<div className="pi-rewind-body">
				<div className="pi-rewind-quote">{turn.text || "(附件消息)"}</div>
				<div className="pi-rewind-note">当前会话将回到发送这条消息之前，原对话保存在「历史版本」中。</div>
				{snapshot?.busy ? (
					<div className="pi-rewind-warn">
						{canStop
							? "当前对话仍在运行。仅回退对话会自动停止运行；若要恢复文件，请先停止并重新预览。"
							: "没有停止权限，请等待运行结束。"}
					</div>
				) : null}
				{turn.text ? (
					<label className="pi-rewind-check">
						<input
							type="checkbox"
							checked={fillComposer}
							disabled={!!busyText}
							onChange={(e) => setFillComposer(e.target.checked)}
						/>
						<span>将原消息填回底部输入框方便修改</span>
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
								<div className="pi-rewind-radio-title">仅回退对话</div>
								<div className="pi-rewind-radio-desc">保留当前磁盘上的代码与文件改动，零磁盘风险。</div>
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
								<div className="pi-rewind-radio-title">回退对话 + 恢复工作区文件</div>
								<div className="pi-rewind-radio-desc">
									还原仓库文件到快照状态（目录：{checkpoint.folder}），恢复前会自动保存当前磁盘备份支持撤销。
								</div>
								{withFiles ? (
									<>
										<CheckpointPreviewBox {...diff} />
										<div className="pi-rewind-warn" style={{ marginTop: 8 }}>
											仅恢复受快照跟踪的仓库文件；外部命令副作用（如 git
											push、数据库变更、全局包安装）无法撤销。
										</div>
									</>
								) : null}
							</div>
						</label>
					</div>
				) : (
					<div className="pi-rewind-note">
						{snapshot?.gitRepo
							? "该节点未记录文件修改快照，将仅回退对话。"
							: "当前目录不是 Git 仓库，仅支持对话回退。"}
					</div>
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
					取消
				</button>
				<button
					type="button"
					className="pi-rewind-btn"
					data-primary={!withFiles ? "" : undefined}
					data-danger={withFiles ? "" : undefined}
					disabled={blocked || !!busyText}
					onClick={() => void confirm()}
				>
					{busyText ?? (withFiles ? "确认回退并恢复文件" : "确认回退对话")}
				</button>
			</div>
		</div>
	);
}

function TimelineModal({ initialTab }: { readonly initialTab: "turns" | "branches" }) {
	const { snapshot, conversation, actions, busyText, canConfigure } = useRewindState();
	const [tab, setTab] = useState<"turns" | "branches">(initialTab);

	return (
		// biome-ignore lint/a11y/useKeyWithClickEvents: Escape is handled by window keydown listener
		<div
			className="pi-rewind-dialog"
			role="dialog"
			aria-modal="true"
			aria-label="时间线与历史版本"
			onClick={(e) => e.stopPropagation()}
		>
			<div className="pi-rewind-header">
				<h3 className="pi-rewind-title">时间线与历史版本</h3>
				<button type="button" className="pi-rewind-close" onClick={() => openRewindDialog(null)} aria-label="关闭">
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
					对话时间线 ({snapshot?.turns.length ?? 0})
				</button>
				<button
					type="button"
					className="pi-rewind-tab"
					data-active={tab === "branches" ? "" : undefined}
					onClick={() => setTab("branches")}
				>
					历史版本 ({snapshot?.branches.length ?? 0})
				</button>
			</div>
			<div className="pi-rewind-body">
				{!snapshot ? (
					<div className="pi-rewind-note">正在加载当前会话记录…</div>
				) : tab === "turns" ? (
					snapshot.turns.length === 0 ? (
						<div className="pi-rewind-note">当前版本还没有已发送的消息。</div>
					) : (
						<div className="pi-rewind-list">
							{snapshot.turns.map((turn) => (
								<div className="pi-rewind-list-item" key={turn.userEntryId}>
									<div className="pi-rewind-list-main">
										<div className="pi-rewind-list-title">
											#{turn.index + 1} {turn.text.replace(/\s+/g, " ") || "(图片/附件消息)"}
											{turn.checkpoint ? (
												<span className="pi-rewind-badge" data-git="">
													Git 快照
												</span>
											) : null}
											{turn.forkGroup ? (
												<span className="pi-rewind-badge">
													版本 {turn.forkGroup.index + 1}/{turn.forkGroup.total}
												</span>
											) : null}
										</div>
										{turn.answerPreview ? (
											<div className="pi-rewind-list-sub">回复：{turn.answerPreview}</div>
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
												编辑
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
												回退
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
											版本 #{idx + 1}（共 {br.turnCount} 轮）
											{isCurrent ? <span className="pi-rewind-badge">当前</span> : null}
										</div>
										<div className="pi-rewind-list-sub">分叉首句：{br.firstDiffPreview}</div>
										{br.lastPreview !== br.firstDiffPreview ? (
											<div className="pi-rewind-list-sub">最新消息：{br.lastPreview}</div>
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
												切换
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
						↩ 撤销上次文件恢复
					</button>
				) : null}
				<span className="pi-rewind-note" style={{ marginRight: "auto" }}>
					空输入框双击 Esc 可随时打开
				</span>
				<button type="button" className="pi-rewind-btn" onClick={() => openRewindDialog(null)}>
					关闭
				</button>
			</div>
		</div>
	);
}

export function RewindOverlayRoot() {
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
							撤销文件恢复
						</button>
					) : null}
					<button
						type="button"
						className="pi-rewind-close"
						onClick={() => showRewindToast(null)}
						aria-label="关闭提示"
					>
						×
					</button>
				</output>
			) : null}
		</>
	);
}
