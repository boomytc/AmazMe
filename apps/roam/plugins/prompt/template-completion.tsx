// The prompt templates' `/` completion (target §18, "Completions"), typed at the start of a message or after whitespace.
// The list is held as the person: the machine rule decides. A pick inserts `/<name> ` as plain text; the worker fills
// the template in at the send.

import type { FacetSelf, WorkspaceId } from "@earendil-works/pi-roam/v1";
import { useHeld, useMessages, useRegistry } from "@earendil-works/pi-roam/v1/web";
import { composerPart, type TextItem, type TextSourceProps } from "@earendil-works/pi-roam/v1/web/transcript";
import { useMemo } from "react";
import {
	type At,
	type ListedProps,
	LocatedSource,
	useListed,
	useReportListed,
	useSwitchesInEffect,
} from "./composer-place.tsx";
import { TemplatesKind } from "./contract.ts";
import { SkillPages } from "./contract.web.ts";
import { matchingTemplates, offeredTemplates } from "./found-search.ts";
import { messages } from "./messages.ts";
import type { Switches } from "./offered.ts";
import { promptPlugin } from "./plugin.ts";
import { type FoundTemplates, TemplatesList } from "./templates-list.ts";

/** Contributes the `/` completion of prompt templates to the composer. */
export function templateCompletion(self: FacetSelf): void {
	composerPart(self, {
		slot: "suggestions",
		part: promptPlugin.id("templates"),
		trigger: { character: "/", position: "start" },
		inline: true,
		completes: { kind: "text", title: messages.message("templatesTitle"), source: TemplateSource },
	});
}

/** The templates matching the query where an agent of the composer works. */
function TemplateSource(props: TextSourceProps) {
	return <LocatedSource {...props} Listed={ListedTemplates} />;
}

/** The templates the server finds at `at`, kept by the switches in effect at the scope's workspace. */
function ListedTemplates(props: ListedProps<TextItem>) {
	useReportListed(props, useTemplates(props.scope.workspace, props.at), matchingTemplates);
	return null;
}

/** Templates reserve their existing slash names in the skill menu too. */
export function useTemplates(workspace: WorkspaceId, at: Pick<At, "machine" | "folder">) {
	const { t } = useMessages(messages);
	const switches = useSwitchesInEffect(workspace, TemplatesKind);
	const params = switches.kind === "ready" ? { workspace, machine: at.machine, folder: at.folder } : undefined;
	const hold = useHeld(TemplatesList, params, LOOKED);
	const looked = hold.kind === "ready" ? hold.held.data.looked : undefined;
	const pages = useRegistry(SkillPages);
	const list = useListed(hold, looked, switches, offeredOf, t("templatesFailed"));
	return useMemo(
		() =>
			list.kind === "ready" && pages?.size
				? { ...list, entries: list.entries.filter((t) => !pages.has(t.name)) }
				: list,
		[pages, list],
	);
}

/** The templates of a find that `switches` offer. */
const offeredOf = ({ templates }: FoundTemplates, switches: Switches) => offeredTemplates(templates, switches);

/** What the source reads of the list: its look. */
const LOOKED = ["looked"] as const;
