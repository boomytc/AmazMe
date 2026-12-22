// A rail row's access mark (target §20, "The rail"): at the row's end before its time, small and muted as "Opens in",
// a lock while the place is Private, else a people icon while the place itself gives someone besides the reader a
// role: its row's own access as its level's children list carries it (`RowAccess`; access from above shows on the
// place that gives it, never on every place below); a bolt before it while the session's agents hold elevations
// (target §11 "Elevations": `RowAccess.elevated`, listed in the session's dock, `session-elevated.tsx`). Its tooltip
// says how many. Nobody online is shown here: who is in a session is its chip's (`session-here.tsx`). Invite links are
// Share's alone.

import { Tooltip } from "@earendil-works/elanor-react";
import type { RowAccess } from "@earendil-works/pi-roam/v1";
import { BoltIcon, GroupIcon, LockIcon, useMessages } from "@earendil-works/pi-roam/v1/web";
import { useLocalFirst } from "@earendil-works/pi-roam/v1/web/things";
import { messages } from "./messages.ts";
import styles from "./rail.module.css";

/** A place's mark for its own `access` (see the file's head); nothing while it is neither Private nor shared itself. */
export function RailAccess({ access }: { readonly access: RowAccess }) {
	const { t } = useMessages(messages);
	const localFirst = useLocalFirst();
	const showPrivate = !localFirst && access.private;
	const showShared = !localFirst && access.count > 0;
	if (!showPrivate && !showShared && access.elevated === 0) return null;
	const label = [
		...(access.elevated > 0 ? [t("elevatedCount", access.elevated)] : []),
		...(showPrivate ? [t("accessPrivate")] : []),
		...(showShared ? [t("accessShared", access.count)] : []),
	].join(" · ");
	return (
		<Tooltip.Root>
			<Tooltip.Trigger
				render={
					<span
						aria-label={label}
						className={styles.access}
						data-coding-access={showPrivate ? "private" : showShared ? "shared" : "elevated"}
						data-coding-access-elevated={access.elevated > 0 ? String(access.elevated) : undefined}
						role="img"
					/>
				}
			>
				{access.elevated > 0 ? <BoltIcon /> : null}
				{showPrivate ? <LockIcon /> : showShared ? <GroupIcon /> : null}
			</Tooltip.Trigger>
			<Tooltip.Portal>
				<Tooltip.Positioner>
					<Tooltip.Popup>{label}</Tooltip.Popup>
				</Tooltip.Positioner>
			</Tooltip.Portal>
		</Tooltip.Root>
	);
}
