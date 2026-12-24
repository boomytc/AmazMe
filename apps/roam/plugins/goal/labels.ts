// Goal labels use the workspace locale, independent of the model's response language.
import { useMessages } from "@earendil-works/pi-roam/v1/web";
import { missingInterview } from "./contract.ts";
import { goalPlugin } from "./plugin.ts";

const title = {
	goalTitle: "Goal",
	updated: "Updated goal",
	updating: "Updating goal",
	updates: (n: number) => (n === 1 ? "Updated goal" : `Updated goal ${n} times`),
};
export const messages = goalPlugin.messages({
	en: title,
	"zh-Hans": {
		goalTitle: "目标",
		updated: "已更新目标",
		updating: "正在更新目标",
		updates: (n: number) => `已更新目标 ${n} 次`,
	},
	"zh-Hant": {
		goalTitle: "目標",
		updated: "已更新目標",
		updating: "正在更新目標",
		updates: (n: number) => `已更新目標 ${n} 次`,
	},
	de: title,
	es: title,
	fr: title,
	ja: title,
	ko: title,
});
// Keep both translations at the same key. Resolve them once, outside the render path.
function labels(pair: (english: string, chinese: string) => string) {
	return {
		title: pair("Goal", "目标"),
		objective: pair("Objective", "目标描述"),
		active: pair("In progress", "进行中"),
		waiting: pair("Waiting", "等待中"),
		reviewing: pair("Reviewing", "审核中"),
		paused: pair("Paused", "已暂停"),
		blocked: pair("Blocked", "受阻"),
		limited: pair("Limit reached", "已达上限"),
		complete: pair("Completed", "已完成"),
		cancelled: pair("Cancelled", "已取消"),
		open: pair("Open goal", "打开目标"),
		steps: pair("Acceptance checks", "验收清单"),
		activity: pair("Activity", "活动记录"),
		history: pair("History", "历史"),
		overview: pair("Overview", "概览"),
		settings: pair("Defaults", "默认设置"),
		turns: pair("Rounds", "轮次"),
		time: pair("Elapsed", "用时"),
		budget: pair("Token budget", "Token 预算"),
		tokens: pair("Tokens", "Token 用量"),
		idle: pair("Stall limit", "连续无进展上限"),
		noCap: pair("0 for no token cap", "0 表示不限制 Token"),
		evidence: pair("Evidence", "验收证据"),
		stale: pair("Needs a new check", "需要重新验证"),
		review: pair("Review", "审核方式"),
		quick: pair("Self-check", "自审"),
		standard: pair("Standard", "标准"),
		strict: pair("Independent", "独立审核"),
		ordered: pair("Check in order", "严格按顺序验收"),
		guided: pair("Clarify first with Grill Me", "先用 Grill Me 澄清需求"),
		pause: pair("Pause", "暂停"),
		resume: pair("Resume", "继续"),
		edit: pair("Edit", "编辑"),
		save: pair("Save", "保存"),
		verify: pair("Verify", "验收"),
		clear: pair("Cancel goal", "取消目标"),
		confirm: pair("Confirm cancellation", "确认取消"),
		back: pair("Back", "返回"),
		focus: pair("Switch to this goal", "切换到此目标"),
		newGoal: pair("New goal", "新目标"),
		start: pair("Start goal", "开始执行"),
		update: pair("Save and run", "保存并执行"),
		empty: pair("Describe the outcome and how to verify it.", "写下期望的结果和可验证的完成条件。"),
		none: pair("No earlier goals in this conversation.", "此对话还没有历史目标。"),
		pending: pair("Preparing acceptance checks…", "正在整理验收条件…"),
		defaults: pair("For new goals in this conversation", "用于本对话之后创建的目标"),
		risk: pair(
			"Standard adds a separate review for complex work. Independent always runs an extra model check.",
			"标准模式对复杂任务追加独立审核。独立审核模式每次验收都会额外调用模型。",
		),
		archive: pair("Archive", "归档"),
		reviewResult: pair("Independent review", "独立审核"),
		receipts: pair("Tool results", "工具结果"),
		latest: pair("Current goal", "当前目标"),
		progress: pair("Verified", "已验证"),
		loading: pair("Loading…", "加载中…"),
		invalid: pair("Unavailable", "暂不可用"),
		source: pair("Source", "来源"),
		answer: pair("View final answer", "查看最终答复"),
		original: pair("View in conversation", "在对话中查看"),
		directions: pair("Additional instructions", "补充要求"),
		reply: pair("Interview reply", "访谈答复"),
		swarm: "Swarm",
		mode: pair("Flexible order", "灵活顺序"),
		required: pair("Check in order", "顺序执行"),
		dismiss: pair("Dismiss", "收起"),
	};
}
const en = labels((english) => english);
const zh = labels((_, chinese) => chinese);
export function useWords() {
	return useMessages(messages).locale?.startsWith("zh") ? zh : en;
}
// Stored events retain their original English keys. Build the translation table once per module.
const chineseEvents = new Map([
	["Ready for review", "等待验收"],
	["Waiting for your answer", "等待你的回答"],
	["Waiting for Swarm", "正在等待 Swarm"],
	[missingInterview, "尚未创建访谈卡，需要先提问。"],
	["Start the requested Swarm and obtain a member report before submitting.", "需要启动指定的 Swarm 并取得成员报告。"],
	["The requested Swarm produced no completed member reports.", "Swarm 尚未交付已完成的成员报告。"],
	["Waiting for agents", "等待智能体返回结果"],
	["Additional instructions", "补充要求"],
	["Interview ended without an answer", "访谈结束，未收到回答"],
	["No active dependency can resume this goal", "没有可唤醒当前目标的任务"],
	["Reviewing evidence", "正在核对证据"],
	["No new evidence across repeated actions", "多轮操作没有新增证据"],
	["Plan recorded", "已制定计划"],
	["Round limit reached", "已达轮次上限"],
	["Token budget reached", "已达 Token 预算"],
	["Switched goals", "已切换目标"],
	["Review new input", "正在核对新增要求"],
	["Verify against current evidence", "重新核对最新证据"],
	["Acceptance checks passed", "验收通过"],
	["Stopped", "已停止"],
	["Paused", "已暂停"],
	["Cancelled", "已取消"],
	["Workspace may have changed. Recheck prior evidence.", "工作区有变化，请重新验证。"],
	["Independent review unavailable. Verify again.", "独立审核暂不可用，请重新验收。"],
	["Define acceptance criteria with goal_update plan.", "仍需明确验收条件"],
]);
const englishOverrides = new Map([
	[missingInterview, "No open interview. Send a question to continue."],
	[
		"Start the requested Swarm and obtain a member report before submitting.",
		"Start the requested Swarm and wait for a member report.",
	],
	["Workspace may have changed. Recheck prior evidence.", "Workspace changed. Verify again."],
]);
export function describe(w: typeof en, value: string) {
	return (w === zh ? chineseEvents : englishOverrides).get(value) ?? value;
}
