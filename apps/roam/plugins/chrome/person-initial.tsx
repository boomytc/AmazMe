// Decorative: the caller names the person. A missing identity always keeps the initial.
import { usePreference } from "@earendil-works/pi-roam/v1/web/preferences";
import { type ComponentProps, useState } from "react";
import type { PersonInitial } from "./contract.web.ts";
import styles from "./person-initial.module.css";
import { Avatar } from "./preferences.ts";

export function PersonInitialPart({ name, size = "medium", mine }: ComponentProps<typeof PersonInitial>) {
	const initial = Array.from(name)[0]?.toUpperCase();
	return (
		<span aria-hidden className={styles.initial} data-person-initial="" data-size={size}>
			{mine ? <MyPicture initial={initial} /> : initial}
		</span>
	);
}

function MyPicture({ initial }: { readonly initial: string | undefined }) {
	const [picture] = usePreference(Avatar);
	const [failed, setFailed] = useState<string>();
	return !picture || picture === failed ? (
		initial
	) : (
		<img alt="" className={styles.picture} draggable={false} onError={() => setFailed(picture)} src={picture} />
	);
}
