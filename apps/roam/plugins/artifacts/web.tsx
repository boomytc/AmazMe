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
} from "@earendil-works/pi-roam/v1/web";
import { SessionParts, type SideCommandsProps, sidePart } from "@earendil-works/pi-roam/v1/web/transcript";
import { useLayoutEffect, useState } from "react";
import { Cleanup } from "./cleanup.tsx";
import { Contents } from "./contents.tsx";
import { Local } from "./local.tsx";
import { artifactsPlugin } from "./plugin.ts";
import { style } from "./style.ts";

const artifactsWeb = plugin("pi.artifacts");
const token = artifactsWeb.sidePart<undefined>("artifacts");
const strings = artifactsPlugin.messages({
	en: { title: "产物", browse: "查看会话产物" },
});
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
		<section data-pi-artifacts="" aria-label="会话产物">
			<div className="ba-top">
				<fieldset aria-label="筛选产物">
					{["全部", "内容", "文件"].map((label, i) => (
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
					title="会话文件清理…"
					aria-label="会话文件清理"
					onClick={() => review("")}
				>
					<DeleteIcon />
				</button>
				<button
					type="button"
					className="ba-icon"
					title="搜索"
					aria-label="搜索"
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
					title="登记文件"
					aria-label="登记文件"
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
					aria-label="搜索产物"
					type="search"
					value={query}
					onChange={(e) => search(e.target.value)}
					placeholder="搜索当前会话的产物…"
				/>
			)}
			<div className="ba-list" key={`${tab}-${adding}`}>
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
