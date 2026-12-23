// Web facet registering the pi.artifacts session side pane, command, and top-level view switcher.

import { defineFacet, type SessionId, Translations } from "@earendil-works/pi-roam/v1";
import {
	AddIcon,
	AppsIcon,
	CloseIcon,
	command,
	DeleteIcon,
	plugin,
	SearchIcon,
	useCommand,
	useMessages,
} from "@earendil-works/pi-roam/v1/web";
import { SessionParts, type SideCommandsProps, sidePart } from "@earendil-works/pi-roam/v1/web/transcript";
import { useLayoutEffect, useState } from "react";
import { Cleanup } from "./cleanup.tsx";
import { Contents } from "./contents.tsx";
import { Local } from "./local.tsx";
import { artifactsPlugin } from "./plugin.ts";
import { strings } from "./strings.ts";
import { style } from "./style.ts";

const artifactsWeb = plugin("pi.artifacts");
const token = artifactsWeb.sidePart<undefined>("artifacts");
const browse = {
	id: artifactsPlugin.id("browse"),
	title: strings.message("browse"),
	icon: AppsIcon,
};

function Commands({ open }: SideCommandsProps<undefined>) {
	useCommand(browse, () => open());
	return null;
}

function Pane({ session }: { session: SessionId }) {
	return <Panel session={session} key={session} />;
}

function Panel({ session }: { session: SessionId }) {
	const { t } = useMessages(strings);
	const [clean, review] = useState<string | null>(null);
	const [query, search] = useState("");
	const [adding, add] = useState(false);
	const [finding, find] = useState(false);
	const [tab, choose] = useState(0);
	const [link, setLink] = useState<{ id: string; name: string } | null>(null);
	useLayoutEffect(() => {
		const sheet = new CSSStyleSheet();
		sheet.replaceSync(style);
		document.adoptedStyleSheets = [...document.adoptedStyleSheets, sheet];
		return () => {
			document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== sheet);
		};
	}, []);
	if (clean !== null)
		return (
			<div data-pi-artifacts="">
				<div className="ba-list">
					<Cleanup session={session} path={clean} onClose={() => review(null)} />
				</div>
			</div>
		);
	return (
		<section data-pi-artifacts="" aria-label={t("panel")}>
			<div className="ba-top">
				<fieldset aria-label={t("filter")}>
					{[t("all"), t("contents"), t("files")].map((label, i) => (
						<button
							type="button"
							key={label}
							aria-pressed={tab === i}
							onClick={() => {
								choose(i);
								add(false);
								setLink(null);
							}}
						>
							{label}
						</button>
					))}
				</fieldset>
				<button
					type="button"
					className="ba-icon"
					title={t("cleanupTip")}
					aria-label={t("cleanup")}
					onClick={() => review("")}
				>
					<DeleteIcon />
				</button>
				<button
					type="button"
					className="ba-icon"
					title={t("search")}
					aria-label={t("search")}
					aria-pressed={finding}
					onClick={() => {
						find(!finding);
						search("");
					}}
				>
					{finding ? <CloseIcon /> : <SearchIcon />}
				</button>
				<button
					type="button"
					className="ba-icon"
					title={t("register")}
					aria-label={t("register")}
					aria-expanded={adding}
					onClick={() => {
						setLink(null);
						add(!adding);
						if (tab === 1) choose(2);
						search("");
						find(false);
					}}
				>
					{adding ? <CloseIcon /> : <AddIcon />}
				</button>
			</div>
			{finding && (
				<input
					// biome-ignore lint/a11y/noAutofocus: user explicitly toggled search input
					autoFocus
					onKeyDown={(e) => {
						if (e.key === "Escape" && !e.nativeEvent.isComposing) {
							search("");
							find(false);
						}
					}}
					aria-label={t("find")}
					type="search"
					value={query}
					onChange={(e) => search(e.target.value)}
					placeholder={t("placeholder")}
				/>
			)}
			<div className="ba-list" key={`${tab}-${adding}`} data-all={tab === 0 && !adding ? "" : undefined}>
				{tab === 0 && !adding && (
					<div className="ba-combined">{query.trim() ? t("noResults") : t("noArtifacts")}</div>
				)}
				{tab !== 2 && !adding && (
					<Contents
						session={session}
						query={query}
						onLink={(id, name) => {
							setLink({ id, name });
							add(true);
							find(false);
							choose(2);
							search("");
						}}
					/>
				)}
				{tab !== 1 && (
					<Local
						session={session}
						query={query}
						link={link}
						review={review}
						adding={adding}
						onDone={() => {
							setLink(null);
							add(false);
						}}
					/>
				)}
			</div>
		</section>
	);
}

export default defineFacet((_host, self) => {
	self.contribute(Translations, strings.translations);
	command(self, browse);
	self.contribute(SessionParts, [
		sidePart({
			token,
			title: strings.message("title"),
			icon: AppsIcon,
			component: Pane,
			commands: Commands,
		}),
	]);
});
