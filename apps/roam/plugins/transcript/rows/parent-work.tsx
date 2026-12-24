// The two independent disclosures leave the answer visible and constrain long handoffs to their own scroller.
import { ChevronRightIcon, useMessages } from "@earendil-works/pi-roam/v1/web";
import { useLayoutEffect, useState } from "react";
import { AnswerMarkdown } from "../answer-markdown.tsx";
import type { ParentWork } from "../committed-rows.ts";
import { imagesOf, saidOf, textOf } from "../content.ts";
import { messages } from "../messages.ts";
import { ActivityRow } from "./activity-row.tsx";
import { Images } from "./images.tsx";
import styles from "./rows.module.css";

export function ParentWorkRow({ work, expand }: { work: ParentWork; expand: object | undefined }) {
	const { t } = useMessages(messages);
	const { entry, activity, elapsed } = work;
	// Keep a message the reader opened during execution open when its work settles.
	// Each addressed visit may reopen it, even if the same entry was manually closed.
	const [messageOpen, setMessageOpen] = useState(expand !== undefined);
	const [workOpen, setWorkOpen] = useState(expand !== undefined);
	useLayoutEffect(() => {
		if (expand === undefined) return;
		setWorkOpen(true);
		setMessageOpen(true);
	}, [expand]);
	const { content } = saidOf(entry, entry.model?.[0]?.content);
	const message = (
		<details
			className={styles.parent}
			open={messageOpen}
			data-parent-message=""
			onToggle={(event) => {
				if (event.target !== event.currentTarget) return;
				setMessageOpen(event.currentTarget.open);
				if (event.currentTarget.open) setWorkOpen(true);
			}}
		>
			<summary data-keep-place="">
				{t("parentMessage")}
				<ChevronRightIcon aria-hidden />
			</summary>
			<div className={styles.instructions}>
				<Images images={imagesOf(content)} />
				<AnswerMarkdown text={textOf(content)} />
			</div>
		</details>
	);
	if (elapsed === undefined) return message;
	return (
		<details
			className={styles.parent}
			open={workOpen}
			data-parent-work=""
			onToggle={(event) => {
				if (event.target === event.currentTarget) setWorkOpen(event.currentTarget.open);
			}}
		>
			<summary data-keep-place="">
				{t("workedFor", t("stepTime", elapsed))}
				<ChevronRightIcon aria-hidden />
			</summary>
			<div className={styles.workBody}>
				{message}
				{activity && (
					<ActivityRow
						line={activity.key}
						steps={activity.steps}
						state={activity.state}
						answeredAt={activity.answeredAt}
						after={false}
					/>
				)}
			</div>
		</details>
	);
}
