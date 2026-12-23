// Cleanup drawer for adopting, releasing, or trashing session-delivered files via the Lifecycle remote.

import { lastName, type SessionId } from "@earendil-works/pi-roam/v1";
import { useAction, useHeld, useMessages } from "@earendil-works/pi-roam/v1/web";
import { useEffect, useRef, useState } from "react";
import { Finish } from "./finish.tsx";
import { Lifecycle, type Plan } from "./lifecycle.ts";
import { strings } from "./strings.ts";

type Props = { session: SessionId; path: string; onClose: () => void };
const choices = ["adopt", "release", "trash"] as const;
type Action = (typeof choices)[number];

function eligible(item: Plan["items"][number], action: Action) {
	if (action === "release") return item.status === "owned";
	return !item.problem && item.status === (action === "adopt" ? "registered" : "owned");
}

function size(n: number, unknown: string) {
	return n < 0
		? unknown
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
	const { t } = useMessages(strings);
	const actions = { adopt: t("adopt"), release: t("release"), trash: t("trash") };
	const prompts = { adopt: t("adoptPrompt"), release: t("releasePrompt"), trash: t("trashPrompt") };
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
			else if (res.kind === "failed") report({ label, done: [], error: t("unknownResult", res.error) });
		} finally {
			sending.current = false;
			setBusy(false);
			reset();
			setPlan(undefined);
			reload((n) => n + 1);
		}
	}
	return (
		<section className="ba-cleanup" aria-label={t("management")} aria-busy={busy}>
			<header>
				<strong>{path ? t("manageDelivery") : t("cleanup")}</strong>{" "}
				<button type="button" disabled={busy} onClick={onClose}>
					{t("close")}
				</button>
			</header>
			<small>{t("limit")}</small>
			{result && (
				<output>
					{result.done.length > 0 && (
						<details>
							<summary>{t("completed", result.label, result.done.length)}</summary>
							{result.done.map((p) => (
								<div key={p}>{p}</div>
							))}
						</details>
					)}
					{result.error && <div role="alert">{result.error}</div>}
					{!result.done.length && !result.error && t("unchanged")}
				</output>
			)}
			{!api ? (
				<div>{hold.kind === "loading" ? t("loading") : t("unavailable")}</div>
			) : problem ? (
				<div role="alert">{problem}</div>
			) : !plan ? (
				<div>{t("inspecting")}</div>
			) : !plan.items.length ? (
				<div>{t("empty")}</div>
			) : (
				<>
					<fieldset aria-label={t("action")}>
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
									{i.status === "owned" ? t("owned") : t("unowned")} · {size(i.bytes, t("unknown"))}
								</small>
							</label>
							{i.problem && (
								<div>
									<small>{t("protected", i.problem)}</small>
								</div>
							)}
						</div>
					))}
					<div>
						{t("selected", selected.length, plan.items.length)} · {size(total, t("unknown"))}
					</div>
					{confirm && <div>{prompts[action]}</div>}
				</>
			)}
			<footer>
				{confirm ? (
					<button type="button" disabled={busy} onClick={() => setConfirm(false)}>
						{t("cancel")}
					</button>
				) : (
					<button type="button" disabled={!api || busy} onClick={() => reload((n) => n + 1)}>
						{t("recheck")}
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
						{busy ? t("processing") : confirm ? t("confirm", actions[action]) : `${actions[action]}…`}
					</button>
				)}
			</footer>
			{!path && plan && !busy && !confirm && !selected.length && !result?.error && (
				<Finish session={session} left={plan.items.length} />
			)}
		</section>
	);
}
