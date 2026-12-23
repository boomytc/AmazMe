// One design interview question. The inline card owns its heading, while the Inbox already shows the question.
import { checkValue, Question, type Static } from "@earendil-works/pi-roam/v1";
import {
	CloseIcon,
	ExpandLessIcon,
	ExpandMoreIcon,
	type RequestFormProps,
	useMessages,
} from "@earendil-works/pi-roam/v1/web";
import { useId, useRef, useState } from "react";
import styles from "./interview-form.module.css";
import { page } from "./page-messages.ts";
import { choiceLabels, ResponseError } from "./request-card.tsx";

type Props = RequestFormProps<Static<typeof Question.input>, Static<typeof Question.answer>>;

function Words({ text }: { readonly text: string }) {
	const spans = text.split(/(`[^`\n]+`)/);
	return spans.map((span, i) =>
		i % 2 === 0 ? (
			span
		) : (
			// biome-ignore lint/suspicious/noArrayIndexKey: the text of a question is fixed.
			<code key={i}>{span.slice(1, -1)}</code>
		),
	);
}

export function InterviewForm(props: Props & { readonly text: string; readonly change: (value: string) => void }) {
	const { t } = useMessages(page);
	const { input, why, text, compact, canAnswer, pending, failed, answer, decline } = props;
	const [collapsed, setCollapsed] = useState(false);
	const choices = [...new Set(input.choices)];
	const labels = choiceLabels(choices);
	const [writing, setWriting] = useState(() => !choices.includes(text));
	const group = useId();
	const field = useRef<HTMLTextAreaElement>(null);
	const disabled = pending || !canAnswer;
	const tooLong = text.length > 0 && checkValue(Question.answer, { text }) !== undefined;
	const valid = !disabled && !tooLong && text.trim() !== "";
	const change = (text: string, written: boolean) => {
		setWriting(written);
		props.change(text);
	};
	const close = (
		<button
			type="button"
			className={styles.icon}
			aria-label={t("questionEndInterview")}
			title={t("questionEndInterview")}
			disabled={disabled}
			onClick={() => void decline()}
		>
			<CloseIcon />
		</button>
	);
	return (
		<form
			className={compact ? styles.card : styles.sheet}
			data-interview=""
			data-reveal-border=""
			aria-label={t("questionCard")}
			onSubmit={(event) => {
				event.preventDefault();
				if (valid) void answer({ text });
			}}
			onKeyDown={(event) => {
				if (
					disabled ||
					collapsed ||
					event.target === field.current ||
					event.nativeEvent.isComposing ||
					event.altKey ||
					event.ctrlKey ||
					event.metaKey
				)
					return;
				if (!/^[1-9]$/.test(event.key)) return;
				const index = Number(event.key) - 1;
				event.preventDefault();
				if (index === choices.length) field.current?.focus();
				else if (choices[index] !== undefined) change(choices[index], false);
			}}
		>
			{compact && (
				<header className={styles.header}>
					<span aria-hidden="true" className={styles.question}>
						?
					</span>
					<div className={styles.title} data-collapsed={collapsed || undefined}>
						<Words text={input.question} />
						{why && (
							<span className={styles.why}>
								{" "}
								<Words text={why} />
							</span>
						)}
					</div>
					<button
						type="button"
						className={styles.icon}
						aria-label={t(collapsed ? "questionExpand" : "questionCollapse")}
						aria-expanded={!collapsed}
						onClick={() => setCollapsed(!collapsed)}
					>
						{collapsed ? <ExpandLessIcon /> : <ExpandMoreIcon />}
					</button>
					{close}
				</header>
			)}
			<div hidden={collapsed}>
				<fieldset className={styles.options} aria-label={t("questionAnswer")} disabled={disabled}>
					{choices.map((choice, i) => (
						<label key={choice} className={styles.option}>
							<input
								type="radio"
								name={group}
								value={choice}
								checked={!writing && text === choice}
								onChange={() => change(choice, false)}
							/>
							<span className={styles.number} aria-hidden="true">
								{i + 1}
							</span>
							<span>
								{i === 0 && <strong>({t("questionRecommended")}) </strong>}
								<Words text={labels[i]!} />
							</span>
						</label>
					))}
				</fieldset>
				<div className={styles.footer}>
					<label className={styles.other}>
						<span className={styles.number} aria-hidden="true">
							{choices.length + 1}
						</span>
						<textarea
							ref={field}
							rows={1}
							disabled={pending}
							aria-label={t("questionOther")}
							placeholder={t("questionOther")}
							value={writing ? text : ""}
							aria-invalid={tooLong}
							onChange={(event) => change(event.target.value, true)}
							onKeyDown={(event) => {
								if (
									event.key !== "Enter" ||
									event.shiftKey ||
									event.nativeEvent.isComposing ||
									event.keyCode === 229
								)
									return;
								event.preventDefault();
								if (valid) event.currentTarget.form?.requestSubmit();
							}}
						/>
					</label>
					{!compact && close}
					<button
						type="button"
						className={styles.skip}
						disabled={disabled}
						onClick={() => void answer({ text: t("questionSkipped"), skipped: true })}
					>
						{t("questionSkip")}
					</button>
					<button type="submit" className={styles.submit} disabled={!valid}>
						{t(pending ? "questionSubmitting" : "questionSubmit")} <span aria-hidden="true">↵</span>
					</button>
				</div>
				{(failed || tooLong) && (
					<ResponseError>{t(tooLong ? "requestInvalidAnswer" : "requestAnswerFailed")}</ResponseError>
				)}
			</div>
		</form>
	);
}
