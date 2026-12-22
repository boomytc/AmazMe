// Local file artifacts browser showing session-delivered files and pinned local paths in the side pane.

import { Button, Input } from "@earendil-works/elanor-react";
import { idOf, lastName, parentPath, type SessionId } from "@earendil-works/pi-roam/v1";
import { Machine, type MachineId, ThisDevice } from "@earendil-works/pi-roam/v1/environments";
import { type FileEntry, Files } from "@earendil-works/pi-roam/v1/files";
import { AgentKind } from "@earendil-works/pi-roam/v1/sessions";
import {
	CloseIcon,
	DescriptionIcon,
	DownloadIcon,
	FolderIcon,
	InfoIcon,
	LinkIcon,
	Menu,
	MoreHorizIcon,
	RefreshIcon,
	RowNote,
	SettingsIcon,
	useAction,
	useComponent,
	useHeld,
	useManagedThings,
	useMe,
	useNames,
	usePopup,
	useThing,
	useThings,
} from "@earendil-works/pi-roam/v1/web";
import { FilePane, FilePicker, FilesPane } from "@earendil-works/pi-roam/v1/web/files";
import { useSessionSide } from "@earendil-works/pi-roam/v1/web/transcript";
import { type ReactNode, useEffect, useRef, useState, useSyncExternalStore } from "react";
import { useDeliveries } from "./register.web.ts";

type Link = { id: string; name: string };
type Spot = { machine: MachineId; path: string };
type RecordFile = Spot & {
	link?: Link;
	baseline?: { size: number; modified: number };
};
type Item = RecordFile & {
	manual?: boolean;
	delivered?: ReturnType<typeof useDeliveries>["rows"][number];
};
type Props = {
	review: (path: string) => void;
	adding: boolean;
	session: SessionId;
	query: string;
	link: Link | null;
	onDone: () => void;
};

const change = "pi.artifacts.files.changed";
export const storageKey = (session: SessionId, person: string) => `pi.artifacts.v1:${person}:${session}`;
const same = (a: Spot, b: Spot) => a.machine === b.machine && a.path === b.path;

function parse(raw: string | null): RecordFile[] {
	const rows: RecordFile[] = JSON.parse(raw ?? "[]");
	if (
		!Array.isArray(rows) ||
		!rows.every(
			(r) =>
				typeof r?.machine === "string" &&
				typeof r.path === "string" &&
				(r.link === undefined || (typeof r.link?.id === "string" && typeof r.link.name === "string")),
		)
	)
		throw new Error("Invalid registry");
	return rows;
}

function subscribe(fn: () => void) {
	window.addEventListener("storage", fn);
	window.addEventListener(change, fn);
	return () => {
		window.removeEventListener("storage", fn);
		window.removeEventListener(change, fn);
	};
}

function save(key: string, spot: Spot, next: RecordFile | null) {
	const rows = parse(localStorage.getItem(key)).filter((r) => !same(r, spot));
	if (next) rows.unshift(next);
	if (rows.length) localStorage.setItem(key, JSON.stringify(rows));
	else localStorage.removeItem(key);
	window.dispatchEvent(new Event(change));
}

const HERE = { from: "here" } as const;
const LOCATION_FIELDS = ["location"] as const;
const EMPTY_FIELDS = [] as const;

function useRegistry(session: SessionId) {
	const me = useMe();
	const key = me?.kind === "person" ? storageKey(session, me.person) : undefined;
	const raw = useSyncExternalStore(subscribe, () => {
		try {
			return key ? localStorage.getItem(key) : null;
		} catch {
			return undefined;
		}
	});
	// Match pi.files' own agent location. Never guess a machine when location is unavailable.
	const agents = useThings(session, { kind: AgentKind });
	const row = agents.kind === "ready" ? agents.rows.at(-1) : undefined;
	const agent = useThing(AgentKind, session, row?.from === null ? idOf(AgentKind, row) : undefined, LOCATION_FIELDS);
	const devices = useThings(session, { kind: ThisDevice });
	const device = devices.kind === "ready" ? devices.rows.at(-1) : undefined;
	const location = agent.kind === "ready" ? agent.held.data.location : null;
	const machine = location?.machine ?? (agent.kind === "ready" && device ? idOf(Machine, device) : undefined);
	const { rows: delivered, forget, message } = useDeliveries(session);
	const managed = useManagedThings(session, HERE);
	const names = useNames();
	let invalid = raw === undefined;
	let manual: RecordFile[] = [];
	try {
		manual = parse(raw ?? null);
	} catch {
		invalid = true;
	}
	const rows: Item[] = manual.map((r) => {
		const obj = managed.kind === "ready" ? managed.rows.find((x) => x.thing === r.link?.id && x.letIn) : undefined;
		const link =
			r.link && managed.kind === "ready"
				? {
						id: r.link.id,
						name: obj ? names.thing(obj.kind, obj.name) : "内部对象已移走、删除或不可访问",
					}
				: r.link;
		return { ...r, link, manual: true };
	});
	for (const item of delivered) {
		const spot = { machine: item.machine as MachineId, path: item.path };
		const existing = rows.find((r) => same(r, spot));
		if (existing) existing.delivered = item;
		else rows.push({ ...spot, delivered: item });
	}
	return { key, invalid, rows, machine, location, forget, message };
}

const btn = { hierarchy: "tertiary", density: "compact" } as const;

function size(n: number) {
	return n < 1024 ? `${n} B` : n < 1048576 ? `${(n / 1024).toFixed(1)} KB` : `${(n / 1048576).toFixed(1)} MB`;
}

function useMounted() {
	const ref = useRef(false);
	useEffect(() => {
		ref.current = true;
		return () => {
			ref.current = false;
		};
	}, []);
	return ref;
}

export function Local(props: Props) {
	const registry = useRegistry(props.session);
	if (!registry.key) return <RowNote>请登录后查看文件登记。</RowNote>;
	return (
		<LocalView
			key={JSON.stringify([registry.key, registry.machine, props.link?.id])}
			{...props}
			registry={registry}
			store={registry.key}
		/>
	);
}

function LocalView({
	review,
	adding,
	session,
	query,
	link,
	onDone,
	registry,
	store,
}: Props & { registry: ReturnType<typeof useRegistry>; store: string }) {
	const { machine, location, rows, invalid, forget } = registry;
	const hold = useHeld(Files, machine ? { workspace: session, machine } : undefined, EMPTY_FIELDS);
	const filesAction = useAction(hold.kind === "ready" ? hold.held.plain : undefined);
	const Picker = useComponent(FilePicker);
	const [picking, pick] = useState(false);
	const [draft, setDraft] = useState("");
	const [notice, setNotice] = useState("");
	const [limit, more] = useState(20);
	const [busy, setBusy] = useState(false);
	const mounted = useMounted();
	const [replace, setReplace] = useState<Spot | null>(null);
	function register(spot: Spot, baseline?: RecordFile["baseline"]) {
		const existing = rows.find((r) => same(r, spot));
		if (link && existing?.link && existing.link.id !== link.id && (!replace || !same(spot, replace))) {
			setReplace(spot);
			setNotice(`此文件已关联「${existing.link.name}」，再次确认将替换关联。`);
			return;
		}
		const next = link ?? existing?.link;
		try {
			save(store, spot, {
				machine: spot.machine,
				path: spot.path,
				baseline: baseline ?? existing?.baseline,
				...(next ? { link: next } : {}),
			});
		} catch {
			setNotice("登记失败，请检查浏览器存储权限或剩余空间。");
			return;
		}
		setDraft("");
		setNotice("已登记在此浏览器。");
		onDone();
	}
	async function add() {
		if (!machine || hold.kind !== "ready" || busy || invalid) return;
		const path = draft;
		// biome-ignore lint/suspicious/noControlCharactersInRegex: intentionally rejects control characters in file paths
		if (!/^(?:\/|[A-Za-z]:[\\/])/.test(path) || /[\x00-\x1f\x7f\u202a-\u202e\u2066-\u2069]/u.test(path)) {
			setNotice("请输入绝对文件路径。");
			return;
		}
		setBusy(true);
		setNotice("");
		try {
			const res = await filesAction.run((context) => hold.held.plain.info({ path }, context));
			if (!mounted.current) return;
			if (res.kind !== "done") {
				if (res.kind === "failed") setNotice("文件不存在、设备离线或没有读取权限。");
				return;
			}
			const entry = res.value;
			if (entry.kind !== "file") {
				setNotice("请选择文件，而不是文件夹。");
				return;
			}
			register({ machine, path }, { size: entry.size, modified: entry.modified });
		} finally {
			if (mounted.current) setBusy(false);
		}
	}
	const term = query.trim().toLocaleLowerCase();
	const shown = rows.filter((r) => `${r.path} ${r.link?.name ?? ""}`.toLocaleLowerCase().includes(term));
	return (
		<section className="pi-artifacts-local">
			{link && (
				<RowNote
					end={
						<Button {...btn} onClick={onDone}>
							取消关联操作
						</Button>
					}
				>
					为「{link.name}」登记路径，或选择已有文件。仅记录关联，不同步内容。
				</RowNote>
			)}
			{registry.message && <RowNote>{registry.message}</RowNote>}
			{adding && (
				<div className="ba-add">
					<strong>{link ? "关联文件" : "登记文件"}</strong>
					{location && (
						<details>
							<summary>工作目录 · {rows.length} 个登记文件</summary>
							<RowNote>{location.folder}</RowNote>
						</details>
					)}

					{picking && Picker && machine && (
						<Picker
							workspace={session}
							machine={machine}
							start={location?.folder}
							onClose={() => pick(false)}
							onPick={(path) => {
								pick(false);
								setDraft(path);
								setReplace(null);
								setNotice("");
							}}
						/>
					)}
					<div className="art-actions">
						{Picker && (
							<Button {...btn} disabled={busy || !machine} onClick={() => pick(true)}>
								选择文件
							</Button>
						)}
						<Input
							autoComplete="off"
							aria-label="绝对文件路径"
							placeholder="粘贴绝对文件路径"
							value={draft}
							disabled={busy}
							onValueChange={(v: string) => {
								setDraft(v);
								setReplace(null);
								setNotice("");
							}}
							onKeyDown={(e) => {
								if (e.key === "Enter" && !e.nativeEvent.isComposing && e.keyCode !== 229) {
									e.preventDefault();
									void add();
								}
							}}
						/>
						<Button
							{...btn}
							disabled={!draft.trim() || busy || invalid || hold.kind !== "ready"}
							onClick={() => void add()}
						>
							{busy ? "检查中…" : replace?.path === draft.trim() ? "确认替换" : link ? "登记并关联" : "登记文件"}
						</Button>
					</div>
					{invalid ? (
						<RowNote>无法读取本地登记，请检查浏览器存储。</RowNote>
					) : !machine || hold.kind !== "ready" ? (
						<RowNote>等待会话设备或文件访问授权。</RowNote>
					) : null}
					{notice && (
						<output>
							<RowNote>{notice}</RowNote>
						</output>
					)}
					<small>仅在此浏览器保存登记，不会移动文件。</small>
				</div>
			)}
			{!shown.length && !adding && <div className="ba-empty">{term ? "没有匹配的文件。" : "暂无登记文件。"}</div>}
			{shown.slice(0, limit).map((r) => (
				<FileRow
					key={JSON.stringify([r.machine, r.path])}
					row={r}
					session={session}
					store={store}
					review={review}
					forget={forget}
					action={
						link && !invalid && !busy ? (
							<Button {...btn} onClick={() => register(r)}>
								{replace && same(replace, r) ? "确认替换关联" : "关联此文件"}
							</Button>
						) : null
					}
				/>
			))}
			{shown.length > limit && (
				<Button {...btn} onClick={() => more((n) => n + 20)}>
					查看更多（还有 {shown.length - limit} 个）
				</Button>
			)}
		</section>
	);
}

function FileRow({
	review,
	row,
	session,
	store,
	forget,
	action,
}: {
	review: Props["review"];
	row: Item;
	session: SessionId;
	store: string;
	forget: ReturnType<typeof useDeliveries>["forget"];
	action: ReactNode;
}) {
	const menu = usePopup();
	const [details, show] = useState(false);
	const { machine, path } = row;
	const folder = parentPath(path);
	const side = useSessionSide();
	const hold = useHeld(Files, { workspace: session, machine }, EMPTY_FIELDS);
	const files = hold.kind === "ready" ? hold.held.plain : undefined;
	const infoAction = useAction(files);
	const downloadAction = useAction(files);
	const [entry, setEntry] = useState<FileEntry | null>();
	const [revision, refresh] = useState(0);
	const [notice, setNotice] = useState("");
	const [confirm, setConfirm] = useState(false);
	const [removing, setRemoving] = useState(false);
	const [alsoLocal, includeLocal] = useState(false);
	const mounted = useMounted();
	// biome-ignore lint/correctness/useExhaustiveDependencies: revision triggers manual refresh
	useEffect(() => {
		let active = true;
		setEntry(undefined);
		if (files)
			void infoAction
				.overlap((context) => files.info({ path }, context))
				.then((res) => {
					if (active) setEntry(res.kind === "done" && res.value.kind === "file" ? res.value : null);
				});
		return () => {
			active = false;
		};
	}, [files, infoAction.overlap, path, revision]);
	async function download() {
		if (!files || !entry) return;
		const res = await downloadAction.overlap((context) => files.download({ path }, context));
		if (!mounted.current) return;
		if (res.kind !== "done") {
			setNotice("无法下载，请刷新文件状态。");
			return;
		}
		const anchor = document.createElement("a");
		anchor.href = res.value.url;
		anchor.download = entry.name;
		anchor.click();
	}
	function update(next: RecordFile | null) {
		try {
			save(store, row, next);
			setNotice("");
		} catch {
			setNotice("未能修改此浏览器的登记。");
		}
	}
	return (
		<section data-artifact-file="">
			<div className="ba-line">
				<button
					type="button"
					className="ba-file"
					title={path}
					disabled={!entry || !side || !files}
					onClick={() => side?.open(FilePane, { machine, path })}
				>
					<span className="ba-tile">
						<DescriptionIcon />
					</span>
					<span className="ba-name">{entry?.name ?? lastName(path)}</span>
					<span className="ba-meta">
						{row.delivered ? "会话交付" : ""}
						{row.delivered && row.manual ? " · " : ""}
						{row.manual ? "本机登记" : ""} ·{" "}
						{hold.kind === "loading"
							? "连接中…"
							: !files
								? "设备不可用或无权读取"
								: entry === undefined
									? "检查中…"
									: entry === null
										? "文件失效或不可访问"
										: size(entry.size)}
					</span>
				</button>
				{action}
				<button
					type="button"
					className="ba-icon"
					aria-label="下载"
					title="下载"
					disabled={!entry || !files}
					onClick={() => void download()}
				>
					<DownloadIcon />
				</button>
				<Menu.Root popup={menu}>
					<Menu.Trigger
						render={<button type="button" className="ba-icon" aria-label="文件操作" title="文件操作" />}
					>
						<MoreHorizIcon />
					</Menu.Trigger>
					<Menu.Portal>
						<Menu.Positioner align="end" sideOffset={4}>
							<Menu.Popup style={{ minWidth: 184 }}>
								{folder && (
									<Menu.Item
										icon={<FolderIcon />}
										disabled={!side || !files}
										onClick={() => side?.open(FilesPane, { spot: { machine, path: folder } })}
									>
										打开所在目录
									</Menu.Item>
								)}
								<Menu.Item
									icon={
										<svg
											aria-hidden="true"
											width="18"
											height="18"
											viewBox="0 0 24 24"
											fill="none"
											stroke="currentColor"
											strokeWidth="1.8"
										>
											<rect x="8" y="8" width="12" height="13" rx="2" />
											<path d="M15 5V4a1 1 0 0 0-1-1H5a2 2 0 0 0-2 2v10a1 1 0 0 0 1 1h1" />
										</svg>
									}
									onClick={async () => {
										try {
											await navigator.clipboard.writeText(path);
											setNotice("路径已复制。");
										} catch {
											show(true);
											setNotice("剪贴板不可用，请手动复制路径。");
										}
									}}
								>
									复制路径
								</Menu.Item>
								<Menu.Item
									icon={<InfoIcon />}
									onClick={() => {
										show(!details);
										setConfirm(false);
									}}
								>
									{details ? "收起详情" : "文件详情"}
								</Menu.Item>
								<Menu.Item icon={<RefreshIcon />} onClick={() => refresh((n) => n + 1)}>
									刷新
								</Menu.Item>
								{(row.manual || row.link || (row.delivered && forget)) && <Menu.Separator />}
								{row.delivered && forget && (
									<Menu.Item icon={<SettingsIcon />} onClick={() => review(path)}>
										托管与清理…
									</Menu.Item>
								)}
								{row.link && (
									<Menu.Item
										icon={<LinkIcon />}
										onClick={() => update({ machine, path, baseline: row.baseline })}
									>
										解除关联
									</Menu.Item>
								)}
								{row.manual && (
									<Menu.Item icon={<CloseIcon />} onClick={() => update(null)}>
										移除本机记录
									</Menu.Item>
								)}
								{row.delivered && forget && (
									<Menu.Item
										icon={<CloseIcon />}
										disabled={removing}
										onClick={() => {
											show(false);
											setConfirm(true);
											includeLocal(false);
											setNotice("");
										}}
									>
										移除会话交付
									</Menu.Item>
								)}
							</Menu.Popup>
						</Menu.Positioner>
					</Menu.Portal>
				</Menu.Root>
			</div>
			{entry && row.baseline && (entry.size !== row.baseline.size || entry.modified !== row.baseline.modified) && (
				<RowNote>文件大小或修改时间与登记时不同。</RowNote>
			)}
			{details && (
				<div className="ba-details">
					<button type="button" aria-label="收起详情" className="ba-icon" onClick={() => show(false)}>
						<CloseIcon />
					</button>
					<div className="ba-path">{path}</div>
					{row.link && <RowNote>关联记录：{row.link.name}</RowNote>}
					{row.delivered && !forget && <RowNote>仅有会话配置权限的成员可以移除此交付。</RowNote>}
				</div>
			)}
			{confirm && row.delivered && forget && (
				<div className="ba-remove">
					<div>从所有成员的交付列表移除？磁盘原文件将保留。</div>
					{row.manual && (
						<label>
							<input
								type="checkbox"
								checked={alsoLocal}
								disabled={removing}
								onChange={(e) => includeLocal(e.target.checked)}
							/>
							同时移除本机记录和关联（否则仍会显示）
						</label>
					)}
					<footer>
						<button type="button" disabled={removing} onClick={() => setConfirm(false)}>
							取消
						</button>
						<button
							type="button"
							disabled={removing}
							onClick={async () => {
								if (removing || !row.delivered) return;
								setRemoving(true);
								try {
									await forget(row.delivered);
									if (row.manual && alsoLocal) update(null);
									else if (row.manual) setNotice("已从会话移除，仍保留本机记录。");
									setConfirm(false);
								} catch {
									setNotice("未能移除，已托管文件请先解除托管，否则请检查权限。");
								} finally {
									setRemoving(false);
								}
							}}
						>
							{removing ? "正在移除…" : "确认移除"}
						</button>
					</footer>
				</div>
			)}
			{notice && <RowNote>{notice}</RowNote>}
		</section>
	);
}
