// Managed-thing artifacts tab listing session widgets, markdown documents, and canvas boards.

import { Button } from "@earendil-works/elanor-react";
import type { SessionId } from "@earendil-works/pi-roam/v1";
import {
	ErrorLine,
	HereRows,
	InfoIcon,
	LinkIcon,
	RowList,
	RowNote,
	useLinks,
	useManagedThings,
	useMessages,
	useNames,
	type ViewHost,
	ViewHostProvider,
} from "@earendil-works/pi-roam/v1/web";
import { useSessionSide } from "@earendil-works/pi-roam/v1/web/transcript";
import { useMemo, useState } from "react";
import { strings } from "./strings.ts";

const HERE = { from: "here" } as const;
export function Contents({
	session,
	query,
	onLink,
}: {
	session: SessionId;
	query: string;
	onLink: (id: string, name: string) => void;
}) {
	const { t } = useMessages(strings);
	// Use the registry's kind names, not the underscored agent tool identifiers.
	const CONTENT = new Map<string, string>([
		["pi.html-widgets.widget", t("widget")],
		["pi.markdown-documents.document", t("document")],
		["pi.canvas.board", t("canvas")],
	]);

	const [exportId, showExport] = useState<string | null>(null);
	const managed = useManagedThings(session, HERE);
	const names = useNames();
	const side = useSessionSide();
	const outer = useLinks();
	// As in Coding's SessionThings, open actual views in this session, not in a
	// separate app. Other routes remain the surrounding host's responsibility.
	const host = useMemo<ViewHost>(
		() => ({
			open(target, to) {
				if (target.kind === "thing" && side) side.open(target.thing);
				else outer.open(target, to);
			},
		}),
		[side, outer],
	);

	if (managed.kind === "loading") return <RowNote>{t("reading")}</RowNote>;
	if (managed.kind === "failed") return <ErrorLine text={t("readError", managed.error)} />;
	if (managed.kind === "unavailable") return <RowNote>{t("access")}</RowNote>;

	const term = query.trim().toLocaleLowerCase();
	const contents = managed.rows.flatMap((row) => {
		const type = CONTENT.get(row.kind);
		if (!type || row.from !== null || row.fixed || !row.letIn) return [];
		const name = names.thing(row.kind, row.name);
		if (term && !`${name} ${type} ${names.kind(row.kind)}`.toLocaleLowerCase().includes(term)) return [];
		return [{ row, name, type }];
	});
	if (!contents.length) return <div className="ba-empty">{term ? t("noContentMatch") : t("noContent")}</div>;
	return (
		<ViewHostProvider value={host}>
			{contents.map(({ row, name, type }) => (
				<section key={row.thing} data-artifact-thing={row.thing}>
					{/* Keep native permissions, live rename, move, delete confirmation,
              errors and keyboard/mobile handling. One row owns one link action. */}
					<RowList>
						<HereRows workspace={session} rows={[row]} tap="open" />
					</RowList>
					<span className="ba-type">{type} · AmazMe</span>
					<button
						type="button"
						className="ba-icon ba-info"
						aria-label={t("info", name)}
						title={t("export")}
						aria-expanded={exportId === row.thing}
						onClick={() => showExport(exportId === row.thing ? null : row.thing)}
					>
						<InfoIcon />
					</button>
					{exportId === row.thing && (
						<div className="ba-instruction">
							<Button
								hierarchy="tertiary"
								density="compact"
								iconStart={<LinkIcon />}
								aria-label={t("linkTo", name)}
								onClick={() => onLink(row.thing, name)}
							>
								{t("link")}
							</Button>
							<details>
								<summary>{t("guide")}</summary>
								<RowNote>{t("exportHelp")}</RowNote>
								<p>
									{t(
										"exportRequest",
										type,
										row.thing,
										row.kind === "pi.canvas.board"
											? "JSON"
											: row.kind === "pi.html-widgets.widget"
												? "HTML"
												: "Markdown",
									)}
								</p>
							</details>
						</div>
					)}
				</section>
			))}
		</ViewHostProvider>
	);
}
