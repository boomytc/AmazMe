// Shared by the narrow session pane and the main conversation's progress strip.
import { uuidv7 } from "@earendil-works/pi-roam/v1";
import { AgentConversation } from "@earendil-works/pi-roam/v1/sessions";
import { type EntryRecord, useAction, useHeld, usePageSlot, useRegistry } from "@earendil-works/pi-roam/v1/web";
import {
	type EntryRendererProps,
	type SessionPartProps,
	SessionParts,
	type SidePartProps,
	TranscriptEntryLink,
	useSessionSide,
} from "@earendil-works/pi-roam/v1/web/transcript";
import { useEffect, useRef, useState } from "react";
import {
	type Book,
	closed,
	type Goal,
	GoalSession,
	type Policy,
	type Receipt,
	running,
	TEAM_COMMAND,
	valid,
} from "./contract.ts";
import { EditorDraft, GoalDashboard, type GoalDraft, GoalPane, HistorySelection, Seen } from "./contract.web.ts";
import { describe, useWords } from "./labels.ts";
import css from "./panel.module.css";

const read = ["book"] as const;
const none = [] as const;
export function GoalIcon() {
	return (
		<svg
			data-goal-icon=""
			aria-hidden="true"
			viewBox="0 0 24 24"
			width="17"
			height="17"
			fill="none"
			stroke="currentColor"
			strokeWidth="1.8"
			strokeLinecap="round"
			strokeLinejoin="round"
		>
			<circle cx="12" cy="12" r="9" />
			<circle cx="12" cy="12" r="5" />
			<circle cx="12" cy="12" r="1" fill="currentColor" />
		</svg>
	);
}
export function Notice({ entry }: EntryRendererProps<{ id: number; command: string }>) {
	const side = useSessionSide();
	const w = useWords();
	return (
		<button type="button" className={css.link} disabled={!side} onClick={() => side?.open(GoalPane)}>
			<GoalIcon />
			{w.title} {entry.data.id > 0 ? `#${entry.data.id}` : ""} · /goal {entry.data.command}
		</button>
	);
}
function useCommands(props: SessionPartProps) {
	const hold = useHeld(AgentConversation, { session: props.session, conversation: props.conversation }, none);
	const sender = hold.kind === "ready" ? hold.held.can.send : undefined;
	const action = useAction(sender);
	async function send(command: string) {
		if (!sender) return false;
		const result = await action.run((ctx) =>
			sender.submit({ parts: [`/goal ${command}`], whenBusy: "followUp", requestId: uuidv7() }, ctx),
		);
		return result.kind === "done";
	}
	return { send, disabled: action.pending || !sender, error: action.error };
}
function count(g: Goal) {
	return g.tasks.filter((s) => valid(g, s)).length;
}
function Clock({ goal: g }: { goal: Goal }) {
	const [now, set] = useState(Date.now);
	useEffect(() => {
		if (!g.runningSince) return;
		const timer = setInterval(() => set(Date.now()), 1000);
		return () => clearInterval(timer);
	}, [g.runningSince]);
	const seconds = Math.floor((g.elapsed + (g.runningSince ? Math.max(0, now - g.runningSince) : 0)) / 1000);
	return (
		<>
			{Math.floor(seconds / 60)}:{String(seconds % 60).padStart(2, "0")}
		</>
	);
}

export function GoalBar(props: SessionPartProps) {
	const { session, conversation } = props;
	const w = useWords();
	const hold = useHeld(GoalSession, { session, conversation }, read);
	const book = hold.kind === "ready" ? hold.held.data.book : undefined;
	const g = book?.current;
	const side = useSessionSide();
	const [, choose] = usePageSlot(HistorySelection, `${session}:${conversation}`);
	const [seen, mark] = usePageSlot(Seen, `${session}:${conversation}`);
	const [hidden, hide] = useState(0);
	const [expanded, expand] = useState(false);
	const { send, disabled, error } = useCommands(props);
	const panel = book?.panel?.id;
	useEffect(() => {
		if (!panel || panel === seen) return;
		mark(panel);
		hide(0);
		if (side) side.open(GoalPane);
		else expand(true);
	}, [panel, seen, side, mark]);
	if ((!g && !expanded) || (g && closed(g) && hidden === g.id && !expanded)) return null;
	return (
		<>
			{g && (
				<div data-goal-bar={g.phase} className={css.bar}>
					<button
						type="button"
						className={css.launch}
						onClick={() => {
							choose(undefined);
							if (side) side.open(GoalPane);
							else expand(true);
						}}
						title={g.objective}
						aria-label={w.open}
					>
						<GoalIcon />
						<strong>{w[g.phase]}</strong>
						<span className={css.line}>{g.tasks[g.current - 1]?.title || g.objective}</span>
						{g.tasks.length > 0 && (
							<>
								<progress max={g.tasks.length} value={count(g)} aria-label={w.progress} />
								<span>
									{count(g)}/{g.tasks.length}
								</span>
							</>
						)}
					</button>
					{closed(g) ? (
						<button type="button" aria-label={w.dismiss} onClick={() => hide(g.id)}>
							×
						</button>
					) : (
						<button
							type="button"
							disabled={disabled}
							onClick={() => void send(`${running(g) ? "pause" : "resume"} --id ${g.id}`)}
						>
							{running(g) ? w.pause : w.resume}
						</button>
					)}
				</div>
			)}
			{error && <div role="alert">{error}</div>}
			{expanded && (
				<dialog open className={css.inline}>
					<button type="button" onClick={() => expand(false)}>
						{w.back}
					</button>
					<View {...props} />
				</dialog>
			)}
		</>
	);
}
export function Panel({ session, conversation }: SidePartProps<undefined>) {
	return <View key={`${session}:${conversation}`} session={session} conversation={conversation} />;
}
type Tab = "overview" | "history" | "activity" | "settings" | "edit" | "newGoal";
function View(props: SessionPartProps) {
	const w = useWords();
	const hold = useHeld(GoalSession, props, read);
	const held = hold.kind === "ready" ? hold.held : undefined;
	const { overlap } = useAction(held);
	const book = held?.data.book;
	const g = book?.current;
	const [activeTab, setTab] = useState<Tab>("overview");
	const part = `${props.session}:${props.conversation}`;
	const [selection, choose] = usePageSlot(HistorySelection, part);
	const [saved, save] = usePageSlot(EditorDraft, part);
	const [archive, show] = useState<Goal>();
	const [error, showError] = useState("");
	const [confirm, setConfirm] = useState(false);
	const { send, disabled, error: failed } = useCommands(props);
	const panel = book?.panel;
	const wanted =
		selection &&
		selection.request === panel?.id &&
		selection.focused === g?.id &&
		book?.history.some((row) => row.id === selection.id)
			? selection.id
			: undefined;
	const draft =
		saved &&
		saved.focused === g?.id &&
		saved.request === panel?.id &&
		(saved.mode !== "edit" || (g && !running(g) && !closed(g) && saved.revision === g.revision))
			? saved
			: undefined;
	const tab = wanted ? "overview" : (draft?.mode ?? activeTab);
	const access = held?.can.read;
	useEffect(() => {
		if (panel?.id) {
			setTab(panel.tab);
			setConfirm(false);
			showError("");
		}
	}, [panel?.id, panel?.tab]);
	useEffect(() => {
		if (!book) return;
		if (selection && !wanted) choose(undefined);
		if (saved && !draft) save(undefined);
	}, [book, selection, wanted, choose, draft, saved, save]);
	useEffect(() => {
		show(undefined);
		showError("");
		if (!wanted || !access) return;
		let active = true;
		void overlap((ctx) => access.history({ id: wanted }, ctx)).then((result) => {
			if (!active) return;
			if (result.kind === "failed") showError(result.error);
			else if (result.kind === "done") show(result.value);
		});
		return () => {
			active = false;
		};
	}, [wanted, access, overlap]);
	const older = wanted && archive?.id === wanted ? archive : undefined;
	const current = older ?? g;
	function go(next: Tab, id?: number) {
		save((before) => (before === saved ? undefined : before));
		choose((before) =>
			before !== selection ? before : id === undefined ? undefined : { id, request: panel?.id, focused: g?.id },
		);
		setTab(next);
		setConfirm(false);
		showError("");
	}
	async function run(command: string) {
		const flag = g ? ` --id ${g.id}` : "";
		const pos = command.indexOf(" -- ");
		const ok = await send(pos < 0 ? command + flag : command.slice(0, pos) + flag + command.slice(pos));
		if (ok) go("overview");
	}
	if (!book || !held) return <div className={css.panel}>{hold.kind === "loading" ? w.loading : w.invalid}</div>;
	const tabs = ["overview", "activity", "history", "settings"] as const;
	const edit = tab === "newGoal" || tab === "edit" || tab === "settings";
	return (
		<div className={css.panel} data-goal-view={tab}>
			<nav>
				{tabs.map((item) => (
					<button type="button" key={item} aria-pressed={tab === item} onClick={() => go(item)}>
						{w[item]}
					</button>
				))}
			</nav>
			{(error || failed) && <p role="alert">{error || failed}</p>}
			<div className={css.body}>
				{wanted && !older ? (
					!error && <p>{access ? w.loading : w.invalid}</p>
				) : tab === "history" ? (
					<div className={css.group}>
						{g && (
							<button type="button" onClick={() => go("overview")}>
								<b>{w.latest}</b>
								<span>{g.objective}</span>
							</button>
						)}
						{!book.history.length && <p>{w.none}</p>}
						{book.history.map((row) => (
							<button
								type="button"
								data-goal-history={row.id}
								key={row.id}
								onClick={() => go("overview", row.id)}
							>
								<b>
									#{row.id} · {w[row.phase]}
								</b>
								<span>{row.title}</span>
								<small>{new Date(row.at).toLocaleString()}</small>
							</button>
						))}
					</div>
				) : tab === "activity" ? (
					<div className={css.group}>
						{!g?.events.length && <p>{w.none}</p>}
						{g?.events.toReversed().map((e) => (
							<div key={e.seq}>
								<small>{new Date(e.at).toLocaleString()}</small>
								<div>{describe(w, e.text)}</div>
							</div>
						))}
					</div>
				) : edit || !current ? (
					<Editor
						mode={edit ? tab : "newGoal"}
						draft={draft}
						save={(next) => save({ ...next, focused: g?.id, request: panel?.id, revision: g?.revision })}
						book={book}
						run={run}
						disabled={disabled}
						back={g ? () => go("overview") : undefined}
					/>
				) : (
					<>
						{older && (
							<button type="button" onClick={() => go("history")}>
								← {w.history}
							</button>
						)}
						<Summary goal={current} {...props} />
						<div className={css.actions}>
							{older ? (
								!closed(older) && (
									<button
										type="button"
										className={css.primary}
										disabled={disabled}
										onClick={() => void run(`focus ${older.id}`)}
									>
										{w.focus}
									</button>
								)
							) : (
								<>
									{!closed(current) && (
										<button
											type="button"
											className={css.primary}
											disabled={disabled}
											onClick={() => void run(running(current) ? "pause" : "resume")}
										>
											{running(current) ? w.pause : w.resume}
										</button>
									)}
									{!running(current) && !closed(current) && (
										<button type="button" onClick={() => go("edit")}>
											{w.edit}
										</button>
									)}
									{!running(current) && current.phase !== "cancelled" && (
										<button type="button" disabled={disabled} onClick={() => void run("verify")}>
											{w.verify}
										</button>
									)}
									{!running(current) && (
										<button type="button" onClick={() => go("newGoal")}>
											+ {w.newGoal}
										</button>
									)}
									{current.phase === "complete" && (
										<button type="button" disabled={disabled} onClick={() => void run("clear")}>
											{w.archive}
										</button>
									)}
									{!closed(current) && (
										<button
											type="button"
											className={css.danger}
											disabled={disabled}
											onClick={() => (confirm ? void run("clear") : setConfirm(true))}
										>
											{confirm ? w.confirm : w.clear}
										</button>
									)}
									{confirm && (
										<button type="button" onClick={() => setConfirm(false)}>
											{w.back}
										</button>
									)}
								</>
							)}
						</div>
						<Checklist key={current.id} goal={current} {...props} />
					</>
				)}
			</div>
		</div>
	);
}
function EntryLink({ id, text, session, conversation }: SessionPartProps & { id: number; text: string }) {
	return (
		<TranscriptEntryLink session={session} conversation={conversation} entry={id as EntryRecord["id"]}>
			{(href) => (
				<a data-goal-entry={id} href={href}>
					{text} ↗
				</a>
			)}
		</TranscriptEntryLink>
	);
}
function Summary({ goal: g, ...props }: SessionPartProps & { goal: Goal }) {
	const side = useSessionSide();
	const boards = useRegistry(SessionParts)?.flatMap((part) =>
		part.slot === "side" && part.teamRun?.command === TEAM_COMMAND ? [part.teamRun] : [],
	);
	const openRun = boards?.length === 1 ? boards[0]!.open : undefined;
	const w = useWords();
	return (
		<section data-goal-state={g.phase}>
			<div className={css.status}>
				<GoalIcon />
				{w[g.phase]}{" "}
				<small>
					#{g.id} · {w[g.policy.review]}
					{g.team &&
						(openRun && side ? (
							<button type="button" onClick={() => openRun(side, g.team!)}>
								{w.swarm} #{g.team} ↗
							</button>
						) : (
							` · Swarm #${g.team}`
						))}
				</small>
			</div>
			<h2>{g.objective}</h2>
			{g.amendments.length > 0 && (
				<details>
					<summary>
						{w.directions} · {g.amendments.length}
					</summary>
					{g.amendments.map((a, i) => (
						<p key={`${i}:${a}`}>{a}</p>
					))}
					{g.replyEntries?.map((id) => (
						<div key={id}>
							<EntryLink {...props} id={id} text={`${w.reply} #${id}`} />
						</div>
					))}
				</details>
			)}
			<progress aria-label={w.progress} max={g.tasks.length || 1} value={count(g)} />
			<div className={css.stats}>
				<span>
					{w.progress}
					<b>
						{count(g)} / {g.tasks.length}
					</b>
				</span>
				<span>
					{w.time}
					<b>
						<Clock goal={g} />
					</b>
				</span>
				<span>
					{w.turns}
					<b>
						{g.turns} / {g.policy.rounds}
					</b>
				</span>
				<span>
					{w.tokens}
					<b>
						{g.used.toLocaleString()}
						{g.policy.budget ? ` / ${g.policy.budget.toLocaleString()}` : ""}
					</b>
				</span>
			</div>
			{g.note && <div className={css.note}>{describe(w, g.note)}</div>}
			{g.answer && g.phase === "complete" && <EntryLink {...props} id={g.answer} text={w.answer} />}
			{g.reviewed && g.reviewed !== g.note && (
				<p>
					{w.reviewResult} · {g.reviewed}
				</p>
			)}
		</section>
	);
}
function Checklist({ goal: g, ...props }: SessionPartProps & { goal: Goal }) {
	const w = useWords();
	const [source, pick] = useState<Receipt>();
	const proof = useRef<HTMLDivElement>(null);
	useEffect(() => {
		if (source) proof.current?.scrollIntoView({ block: "nearest" });
	}, [source]);
	return (
		<>
			<GoalDashboard goal={g} />
			<h3>
				{w.steps}
				<small>{g.policy.ordered ? w.required : w.mode}</small>
			</h3>
			{!g.tasks.length && running(g) && <p>{w.pending}</p>}
			{g.tasks.map((step, i) => {
				const done = valid(g, step),
					e = step.evidence;
				let depth = 0;
				for (let p = step.parent; p && p <= i && depth < 4; p = g.tasks[p - 1]?.parent) depth++;
				return (
					<details
						key={`${i}:${step.title}`}
						className={css.step}
						data-goal-step={i + 1}
						data-state={done ? "done" : g.current === i + 1 ? "current" : "pending"}
						style={{ marginInlineStart: depth * 13 }}
					>
						<summary>
							<span className={css.mark}>{done ? "✓" : i + 1}</span>
							{step.title}
						</summary>
						<div>{step.check}</div>
						{e && (
							<div>
								<b>{done ? w.evidence : w.stale}</b>
								<div>{e.summary}</div>
								{e.files.map((f) => (
									<code key={f.path} title={f.version}>
										{f.path} · {f.version.slice(-8)}
									</code>
								))}
								{e.sources.map((id) => (
									<button
										type="button"
										data-goal-source={id}
										key={id}
										onClick={() => pick(g.receipts.find((r) => r.id === id))}
									>
										{w.source} #{id} ↗
									</button>
								))}
							</div>
						)}
					</details>
				);
			})}
			{!!g.receipts.length && (
				<details className={css.results}>
					<summary>
						{w.receipts} · {g.receipts.length}
					</summary>
					{g.receipts.toReversed().map((r) => (
						<button type="button" onClick={() => pick(r)} key={r.id}>
							{r.ok ? "✓" : "!"} #{r.id} · {r.operation ?? r.tool}
						</button>
					))}
				</details>
			)}
			{source && (
				<div className={css.proof} ref={proof}>
					<b>
						{source.operation ?? source.tool} · #{source.id}
					</b>{" "}
					<button type="button" onClick={() => pick(undefined)}>
						{w.back}
					</button>
					<Output {...props} key={source.id} receipt={source} />
					<EntryLink {...props} id={source.id} text={w.original} />
				</div>
			)}
		</>
	);
}
function Output({ receipt, ...props }: SessionPartProps & { receipt: Receipt }) {
	const hold = useHeld(AgentConversation, props, none);
	const reader = hold.kind === "ready" ? hold.held.can.read : undefined;
	const { overlap } = useAction(reader);
	const [full, set] = useState("");
	useEffect(() => {
		let current = true;
		if (reader)
			void overlap(async (ctx) => {
				const result = await reader.entries(
					{ minEntry: receipt.id as EntryRecord["id"], maxEntry: receipt.id as EntryRecord["id"], limit: 1 },
					ctx,
				);
				const row = result.items[0] as EntryRecord | undefined;
				const m = row?.model?.[0];
				if (current && row?.id === receipt.id && m?.role === "toolResult")
					set(m.content.map((c) => (c.type === "text" ? c.text : "[media]")).join("\n"));
				return null;
			});
		return () => {
			current = false;
		};
	}, [reader, overlap, receipt]);
	return <pre data-goal-output={full ? "full" : "preview"}>{full || receipt.summary}</pre>;
}
type EditorProps = {
	book: Book;
	mode: GoalDraft["mode"];
	draft: GoalDraft | undefined;
	save: (draft: GoalDraft) => void;
	disabled: boolean;
	run: (command: string) => Promise<void>;
	back?: (() => void) | undefined;
};
function Editor({ mode, draft, save, book, run, disabled, back }: EditorProps) {
	const w = useWords();
	const editing = mode === "edit" ? book.current : undefined;
	const fields = draft ?? {
		mode,
		policy: editing?.policy ?? book.defaults,
		text: editing?.objective ?? "",
		guided: false,
	};
	const { policy: p, text, guided } = fields;
	const change = (policy: Policy) => save({ ...fields, policy });
	return (
		<form
			onSubmit={(e) => {
				e.preventDefault();
				const flags = ` --review ${p.review} --rounds ${p.rounds} --budget ${p.budget} --idle ${p.idle}${p.ordered ? " --ordered" : " --flexible"}`;
				const objective = text.trim();
				void run(
					(mode === "settings" ? "settings" : editing ? "edit" : "") +
						flags +
						(guided ? " --guided" : "") +
						(mode === "settings" || editing?.objective === objective ? "" : ` -- ${objective}`),
				);
			}}
		>
			<h2>{w[mode]}</h2>
			{mode === "settings" ? (
				<p>{w.defaults}</p>
			) : (
				<label>
					{w.objective}
					<textarea
						value={text}
						maxLength={12000}
						rows={5}
						placeholder={w.empty}
						onChange={(e) => save({ ...fields, text: e.target.value })}
					/>
				</label>
			)}
			<label>
				{w.review}
				<select value={p.review} onChange={(e) => change({ ...p, review: e.target.value as Policy["review"] })}>
					{(["quick", "standard", "strict"] as const).map((v) => (
						<option key={v} value={v}>
							{w[v]}
						</option>
					))}
				</select>
			</label>
			<small>{w.risk}</small>
			{(["budget", "rounds", "idle"] as const).map((field) => (
				<label className={css.field} key={field}>
					<span>
						{w[field === "rounds" ? "turns" : field]}
						{field === "budget" && <small>{w.noCap}</small>}
					</span>
					<input
						type="number"
						value={p[field]}
						min={field === "budget" ? 0 : 1}
						max={1000000000}
						required
						onChange={(e) => change({ ...p, [field]: Number(e.target.value) })}
					/>
				</label>
			))}
			<label className={css.field}>
				{w.ordered}
				<input type="checkbox" checked={p.ordered} onChange={(e) => change({ ...p, ordered: e.target.checked })} />
			</label>
			{mode !== "settings" && (
				<label className={css.field}>
					{w.guided}
					<input
						type="checkbox"
						checked={guided}
						onChange={(e) => save({ ...fields, guided: e.target.checked })}
					/>
				</label>
			)}
			<div className={css.actions}>
				<button type="submit" className={css.primary} disabled={disabled || (mode !== "settings" && !text.trim())}>
					{mode === "settings" ? w.save : editing ? w.update : w.start}
				</button>
				{back && (
					<button type="button" onClick={back}>
						{w.back}
					</button>
				)}
			</div>
		</form>
	);
}
