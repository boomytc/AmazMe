import { defineFacet, Translations } from "@earendil-works/pi-roam/v1";
import { type Goal, valid } from "@earendil-works/pi-roam/v1/goal";
import { Components, componentOf, useMessages } from "@earendil-works/pi-roam/v1/web";
import { GoalDashboard } from "@earendil-works/pi-roam/v1/web/goal";
import css from "./dashboard.module.css";
import { panelPlugin } from "./plugin.ts";

const messages = panelPlugin.messages({
	en: {
		title: "Evidence and allowances",
		current: "Current evidence",
		stale: "Needs rechecking",
		pending: "No evidence",
		rounds: "Rounds left",
		tokens: "Tokens left",
		idle: "Rounds without progress",
		rejections: "Review rejections",
		unlimited: "Uncapped",
		empty: "No checks planned yet",
	},
	"zh-Hans": {
		title: "验收分析与剩余额度",
		current: "证据有效",
		stale: "需要复核",
		pending: "待举证",
		rounds: "剩余轮次",
		tokens: "剩余令牌",
		idle: "连续无进展轮次",
		rejections: "审核打回",
		unlimited: "未设上限",
		empty: "尚未制定验收项",
	},
	"zh-Hant": {
		title: "驗收分析與剩餘額度",
		current: "證據有效",
		stale: "需要複核",
		pending: "待舉證",
		rounds: "剩餘輪次",
		tokens: "剩餘權杖",
		idle: "連續無進展輪次",
		rejections: "審核退回",
		unlimited: "未設上限",
		empty: "尚未制定驗收項",
	},
});

export default defineFacet((_host, self) => {
	self.contribute(Translations, messages.translations);
	self.contribute(Components, [componentOf(GoalDashboard, Dashboard)]);
});

function Dashboard({ goal }: { goal: Goal }) {
	const { t, locale } = useMessages(messages);
	const { policy, tasks } = goal;
	const counts = { current: 0, stale: 0, pending: 0 };
	for (const step of tasks) counts[valid(goal, step) ? "current" : step.evidence ? "stale" : "pending"]++;
	const groups = ["current", "stale", "pending"] as const;
	return (
		<details className={css.dashboard} data-goal-dashboard={goal.id}>
			<summary>{t("title")}</summary>
			{tasks.length ? (
				<>
					<div className={css.track} aria-hidden="true">
						{groups.map((group) => (
							<span key={group} data-proof={group} style={{ flex: counts[group] }} />
						))}
					</div>
					<div className={css.legend}>
						{groups.map((group) => (
							<span key={group} data-proof={group}>
								{t(group)} <b>{counts[group]}</b>
							</span>
						))}
					</div>
				</>
			) : (
				<p>{t("empty")}</p>
			)}
			<dl className={css.metrics}>
				<div>
					<dt>{t("rounds")}</dt>
					<dd>{Math.max(0, policy.rounds - goal.turns)}</dd>
				</div>
				<div>
					<dt>{t("tokens")}</dt>
					<dd>{policy.budget ? Math.max(0, policy.budget - goal.used).toLocaleString(locale) : t("unlimited")}</dd>
				</div>
				<div>
					<dt>{t("idle")}</dt>
					<dd>
						{goal.stalled} / {policy.idle}
					</dd>
				</div>
				<div>
					<dt>{t("rejections")}</dt>
					<dd>{goal.rejections}</dd>
				</div>
			</dl>
		</details>
	);
}
