// A Question offers the same checked text or exact choice in both hosts.

import {
	Button,
	Field,
	Fieldset,
	Form,
	Radio,
	SelectionControlAndLabel,
	Separator,
	Stack,
	Text,
	TextArea,
} from "@earendil-works/elanor-react";
import { checkValue, Question, type RequestId, type Static } from "@earendil-works/pi-roam/v1";
import { type RequestFormProps, useMessages } from "@earendil-works/pi-roam/v1/web";
import { createContext, useContext, useId, useState } from "react";
import { InterviewForm } from "./interview-form.tsx";
import { page } from "./page-messages.ts";
import styles from "./request-card.module.css";
import { choiceLabels, RequestActions, ResponseError } from "./request-card.tsx";

type Props = RequestFormProps<Static<typeof Question.input>, Static<typeof Question.answer>>;

/** A visit keeps its own draft in useRequest. Browsing away and back starts a new visit. */
export const QuestionDrafts = createContext<Map<RequestId, string> | undefined>(undefined);

export function QuestionForm(props: Props) {
	const drafts = useContext(QuestionDrafts);
	const [resumed] = useState(() => drafts?.get(props.request));
	const text = props.draft?.text ?? resumed ?? "";
	const change = (value: string) => {
		drafts?.set(props.request, value);
		props.setDraft({ text: value });
	};
	if (props.input.interview && (props.canAnswer || props.refreshing))
		return <InterviewForm {...props} text={text} change={change} />;
	return <StandardQuestion {...props} text={text} change={change} />;
}

function StandardQuestion({
	text,
	change,
	input,
	compact,
	status,
	mine,
	canAnswer,
	answer,
	decline,
	refreshing,
	pending,
	failed,
}: Props & { readonly text: string; readonly change: (value: string) => void }) {
	const { t } = useMessages(page);
	const [invalid, setInvalid] = useState(false);
	const errorId = useId();
	if (!compact && !refreshing && status === "resolved" && mine) {
		return (
			<Stack align="stretch" gap="small">
				<Separator />
				<Text className={styles.label}>{t("questionAnswer")}</Text>
				<Text className={styles.words}>{mine.text}</Text>
			</Stack>
		);
	}
	// Keep the focused text field and its caret on a revision. The prompt, choices and authority require a fresh read.
	if (!canAnswer && !(refreshing && input.choices === undefined)) return null;
	const choices = input.choices === undefined ? undefined : [...new Set(input.choices)];
	const labels = choices && choiceLabels(choices);
	const edit = (value: string) => {
		setInvalid(false);
		change(value);
	};
	const tooLong = choices === undefined && text.length > 0 && checkValue(Question.answer, { text }) !== undefined;
	const valid = choices === undefined ? text.trim() !== "" && !tooLong : choices.includes(text);
	const error = canAnswer && (invalid || tooLong || failed);
	return (
		<Form
			onFormSubmit={() => {
				if (!canAnswer || pending) return;
				if (!valid) setInvalid(true);
				else void answer({ text });
			}}
		>
			<Stack align="stretch" gap={compact ? "small" : "medium"}>
				{choices === undefined ? (
					<Field.Root invalid={invalid || tooLong}>
						<TextArea
							aria-describedby={error ? errorId : undefined}
							aria-label={t("questionAnswer")}
							placeholder={t("questionAnswer")}
							disabled={pending}
							onValueChange={edit}
							rows={compact ? 2 : 4}
							value={text}
						/>
					</Field.Root>
				) : (
					<Fieldset.Root
						disabled={pending}
						render={
							<Radio.Group
								aria-label={t("questionAnswer")}
								aria-describedby={error ? errorId : undefined}
								aria-invalid={invalid}
								onValueChange={edit}
								value={text}
							/>
						}
					>
						<Stack align="stretch" gap={compact ? "xxSmall" : "small"}>
							{choices.map((choice, index) => (
								<SelectionControlAndLabel
									key={choice}
									control={
										<Radio.Root data-coding-answer={choice} value={choice}>
											<Radio.Indicator />
										</Radio.Root>
									}
								>
									{labels?.[index]}
								</SelectionControlAndLabel>
							))}
						</Stack>
					</Fieldset.Root>
				)}
				{error && (
					<ResponseError>
						<span id={errorId}>{t(invalid || tooLong ? "requestInvalidAnswer" : "requestAnswerFailed")}</span>
					</ResponseError>
				)}
				<RequestActions pending={pending || !canAnswer} decline={decline}>
					<Button disabled={!canAnswer || tooLong || (compact && !valid)} pending={pending} type="submit">
						{t(pending ? "questionSubmitting" : "questionSubmit")}
					</Button>
				</RequestActions>
			</Stack>
		</Form>
	);
}
