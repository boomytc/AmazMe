// Explicit command. Questions and their receipts belong to the existing workspace request lifecycle.
import type { NativeSkill } from "./contract.worker.ts";

export const grillMe: NativeSkill = {
	name: "grill-me",
	instructions: `<skill name="grill-me">
Interview the user in their language until you share an understanding of their task. Start from the conversation and available evidence. Explore the codebase for factual answers yourself within the user's permissions. If the goal is still missing ask for it. Defer implementation during the interview.
Walk the relevant branches of the design, resolving dependencies one decision at a time. Choose the highest-impact unresolved decision. Ask exactly one short question per turn with 2–4 distinct answers. Put your recommendation FIRST and one brief reason in why. Keep choices plain. Never include a recommendation label, rationale, numbering or markup in a choice. The card supplies recommendation, write-in and skip controls. Do not repeat the card in chat.
Use codemode: return await tools.pi__things__workspace__ask({question, choices, why, interview:true}). If unavailable, ask one question in chat with a recommendation, alternatives, write-in and skip. After an open receipt end the turn immediately. Do not ask another question or take dependent action until that request's status arrives. A receipt or a selected default is not consent.
Adapt to each answer. answer.skipped means move on and keep that decision unresolved. A decline ends the interview. On cancellation by message withdraw the pending request if possible and stop. Once aligned summarize decisions and unresolved points briefly. Continue only the work originally requested. For an interview or plan alone, stop after delivering it.
</skill>`,
};
