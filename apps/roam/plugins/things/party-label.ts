// How the page labels and marks a party a list row names (target §14).
// The server sends no label only for an agent the reader may not name (the hidden-names rule: "an agent"), so that
// label, in the reader's language, is the page's.

import type { Party } from "@earendil-works/pi-roam/v1";
import { thingsMessages as messages } from "@earendil-works/pi-roam/v1";
import { GroupIcon, PersonIcon, SmartToyIcon, useMe, useMessages } from "@earendil-works/pi-roam/v1/web";
import { PersonInitial } from "@earendil-works/pi-roam/v1/web/chrome";
import { type ComponentType, createElement, useCallback, useMemo } from "react";

/** The page's label of a party a row names with `label` (see the file's head). */
export function usePartyLabel(): (party: Party, label: string) => string {
	const named = useMessages(messages).t;
	// Only an agent the reader may not name has no label. One function while the language stays.
	return useCallback((_party, label) => (label !== "" ? label : named("anAgent")), [named]);
}

/** A party's icon: a person's, a group's, an agent's. */
export function partyIcon(party: Party): ComponentType {
	return ICONS[party.kind];
}

/** The parties' icons, by kind. */
const ICONS: Readonly<Record<Party["kind"], ComponentType>> = {
	person: PersonIcon,
	group: GroupIcon,
	agent: SmartToyIcon,
};

/** A party's mark on a row (see the file's head): one component per kind, name and self flag, so the row's icon stays mounted. */
export function usePartyMark(party: Party, name: string): ComponentType {
	const kind = party.kind;
	const me = useMe();
	const mine = party.kind === "person" && me?.kind === "person" && party.person === me.person;
	return useMemo(
		() => (kind === "person" ? () => createElement(PersonInitial, { name, mine }) : ICONS[kind]),
		[kind, name, mine],
	);
}
