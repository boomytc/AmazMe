// Cleanup drawer for adopting, releasing, or trashing session-delivered files via the Lifecycle remote.

import { lastName, type SessionId } from "@earendil-works/pi-roam/v1";
import { useAction, useHeld } from "@earendil-works/pi-roam/v1/web";
import { useEffect, useRef, useState } from "react";
import { Finish } from "./finish.tsx";
import { Lifecycle, type Plan } from "./lifecycle.ts";

type Props = { session: SessionId; path: string; onClose: () => void };
const actions = {
	adopt: "托管",
	release: "解除托管",
	trash: "移至废纸篓",
} as const;
type Action = keyof typeof actions;
const choices = Object.keys(actions) as Action[];
const prompts = {
	adopt: "我确认所选文件均为本会话专属临时文件，同意绑定当前文件指纹。",
	release: "仅解除托管，磁盘文件将保留。",
	trash: "原文件将移至本机废纸篓并移除会话登记。请按原文件名查找带随机前缀的文件，需手动拖回。此操作不会删除会话。",
};

function eligible(item: Plan["items"][number], action: Action) {
	if (action === "release") return item.status === "owned";
	return !item.problem && item.status === (action === "adopt" ? "registered" : "owned");
}

function size(n: number) {
	return n < 0
		? "大小未知"
		: n < 1024
			? `${n} B`
			: n < 1048576
				? `${(n / 1024).toFixed(1)} KB`
				: `${(n / 1048576).toFixed(1)} MB`;
}

export function Cleanup(props: Props) {
	return <Review key={JSON.stringify([props.session, props.path])} {...props} />;
}

function Review({ session, path, onClose }: Props) {
	const hold = useHeld(Lifecycle, { session }, [] as const);
	const api = hold.kind === "ready" ? hold.held.plain : undefined;
	const loader = useAction(api);
	const mutator = useAction(api);
	const [plan, setPlan] = useState<Plan>();
	const [revision, reload] = useState(0);
	const [problem, setProblem] = useState("");
	const [action, choose] = useState<Action>("adopt");
	const [paths, select] = useState<string[]>([]);
	const [confirm, setConfirm] = useState(false);
	const [busy, setBusy] = useState(false);
	const sending = useRef(false);
	const [result, report] = useState<{
		label: string;
		done: readonly string[];
		error: string;
	}>();
	function reset() {
		select([]);
		setConfirm(false);
	}
	// biome-ignore lint/correctness/useExhaustiveDependencies: revision triggers manual reload
	useEffect(() => {
		let live = true;
		setPlan(undefined);
		setProblem("");
		select([]);
		setConfirm(false);
		if (api)
			void loader
				.overlap((context) => api.preview({ path }, context))
				.then((res) => {
					if (!live) return;
					if (res.kind === "done") {
						choose(choices.find((a) => res.value.items.some((i) => eligible(i, a))) ?? "adopt");
						setPlan(res.value);
					} else {
						setProblem(res.error);
					}
				});
		return () => {
			live = false;
		};
	}, [api, loader.overlap, path, revision]);
	const selected = plan?.items.filter((i) => paths.includes(i.path) && eligible(i, action)) ?? [];
	const total = selected.some((i) => i.bytes < 0) ? -1 : selected.reduce((n, i) => n + i.bytes, 0);
	async function apply() {
		if (!api || !plan || !confirm || !selected.length || sending.current) return;
		sending.current = true;
		setBusy(true);
		report(undefined);
		const label = actions[action];
		try {
			const res = await mutator.run((context) =>
				api.apply({ token: plan.token, action, paths: selected.map((i) => i.path) }, context),
			);
			if (res.kind === "done") report({ label, ...res.value });
			else if (res.kind === "failed") report({ label, done: [], error: `未能确认操作结果：${res.error}` });
		} finally {
			sending.current = false;
			setBusy(false);
			reset();
			setPlan(undefined);
			reload((n) => n + 1);
		}
	}
	return (
		<section className="ba-cleanup" aria-label="交付文件管理" aria-busy={busy}>
			<header>
				<strong>{path ? "管理交付文件" : "会话文件清理"}</strong>{" "}
				<button type="button" disabled={busy} onClick={onClose}>
					关闭
				</button>
			</header>
			{!path && (
				<small>只列出会话交付。先托管专属临时文件，再按需移至废纸篓。归档或直接删除会话不会清理磁盘文件。</small>
			)}
			{result && (
				<output>
					{result.done.length > 0 && (
						<details>
							<summary>
								{result.label}完成 · {result.done.length} 个文件
							</summary>
							{result.done.map((p) => (
								<div key={p}>{p}</div>
							))}
						</details>
					)}
					{result.error && <div role="alert">{result.error}</div>}
					{!result.done.length && !result.error && "没有文件发生变化。"}
				</output>
			)}
			{!api ? (
				<div>{hold.kind === "loading" ? "正在连接…" : "暂不可用，请检查权限或重新打开。"}</div>
			) : problem ? (
				<div role="alert">{problem}</div>
			) : !plan ? (
				<div>正在检查交付文件…</div>
			) : !plan.items.length ? (
				<div>暂无会话交付文件。</div>
			) : (
				<>
					<fieldset aria-label="选择操作">
						{choices.map((a) => (
							<button
								key={a}
								type="button"
								aria-pressed={action === a}
								disabled={busy || confirm || !plan.items.some((i) => eligible(i, a))}
								onClick={() => {
									choose(a);
									reset();
								}}
							>
								{actions[a]}
							</button>
						))}
					</fieldset>
					{plan.items.map((i) => (
						<div key={i.path}>
							<label title={i.path}>
								<input
									type="checkbox"
									checked={paths.includes(i.path)}
									disabled={busy || confirm || !eligible(i, action)}
									onChange={(e) => {
										const on = e.target.checked;
										select((list) => (on ? [...list, i.path] : list.filter((p) => p !== i.path)));
									}}
								/>{" "}
								<bdi>{confirm && paths.includes(i.path) ? i.path : lastName(i.path)}</bdi>{" "}
								<small>
									{i.status === "owned" ? "已托管" : "未托管"} · {size(i.bytes)}
								</small>
							</label>
							{i.problem && (
								<div>
									<small>保护：{i.problem}</small>
								</div>
							)}
						</div>
					))}
					<div>
						已选 {selected.length} / {plan.items.length} · {size(total)}
					</div>
					{confirm && <div>{prompts[action]}</div>}
				</>
			)}
			<footer>
				{confirm ? (
					<button type="button" disabled={busy} onClick={() => setConfirm(false)}>
						取消
					</button>
				) : (
					<button type="button" disabled={!api || busy} onClick={() => reload((n) => n + 1)}>
						重新检查
					</button>
				)}
				{plan && plan.items.length > 0 && (
					<button
						type="button"
						disabled={busy || !selected.length || !api}
						onClick={(event) => {
							if (!confirm) setConfirm(true);
							else if (event.detail < 2) void apply();
						}}
					>
						{busy ? "处理中…" : `${confirm ? "确认" : ""}${actions[action]}${confirm ? "" : "…"}`}
					</button>
				)}
			</footer>
			{!path && plan && !busy && !confirm && !selected.length && !result?.error && (
				<Finish session={session} left={plan.items.length} />
			)}
		</section>
	);
}
