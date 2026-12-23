// The built-in question request and its answer validation.

import { invalid } from "@earendil-works/chord";
import { messages } from "./messages.ts";
import { thingsPlugin } from "./plugin.ts";
import { QuestionAnswer, QuestionInput } from "./request-contract.ts";
import { participant } from "./rungs.ts";

export const Question = thingsPlugin.request("question", {
	version: 1,
	input: QuestionInput,
	answer: QuestionAnswer,
	workerRaise: true,
	answeredBy: { atLeast: participant },
	describe: ({ question }) => question,
	validateAnswer: ({ choices, interview }, { text, skipped }) => {
		if (interview ? text.trim() === "" : skipped)
			throw invalid("args", "Invalid question answer.", { message: messages.message("requestAnswerInvalid") });
		if (!interview && choices !== undefined && !choices.includes(text))
			throw invalid("args", "Choose one of the offered answers.", {
				message: messages.message("requestChooseAnswer"),
			});
	},
	waiting: "Waiting for an answer",
});
