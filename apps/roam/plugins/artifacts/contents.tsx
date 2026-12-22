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
	useNames,
	type ViewHost,
	ViewHostProvider,
} from "@earendil-works/pi-roam/v1/web";
import { useSessionSide } from "@earendil-works/pi-roam/v1/web/transcript";
import { useMemo, useState } from "react";

const HERE = { from: "here" } as const;
// Use the registry's kind names, not the underscored agent tool identifiers.
const CONTENT = new Map<string, string>([
	["pi.html-widgets.widget", "交互组件"],
	["pi.markdown-documents.document", "Markdown 文档"],
	["pi.canvas.board", "画板"],
]);

export function Contents({
	session,
	query,
	onLink,
}: {
	session: SessionId;
	query: string;
	onLink: (id: string, name: string) => void;
}) {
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

	if (managed.kind === "loading") return <RowNote>正在读取会话产物…</RowNote>;
	if (managed.kind === "failed") return <ErrorLine text={`无法读取产物：${managed.error}`} />;
	if (managed.kind === "unavailable") return <RowNote>当前会话的内容不可用或无查看权限。</RowNote>;

	const term = query.trim().toLocaleLowerCase();
	const contents = managed.rows.flatMap((row) => {
		const type = CONTENT.get(row.kind);
		if (!type || row.from !== null || row.fixed || !row.letIn) return [];
		const name = names.thing(row.kind, row.name);
		if (term && !`${name} ${type} ${names.kind(row.kind)}`.toLocaleLowerCase().includes(term)) return [];
		return [{ row, name, type }];
	});
	if (!contents.length) return <div className="ba-empty">{term ? "没有匹配的内部产物。" : "暂无会话内容"}</div>;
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
						aria-label={`${name} 的详情`}
						title="关联与导出"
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
								aria-label={`为「${name}」关联文件`}
								onClick={() => onLink(row.thing, name)}
							>
								关联文件
							</Button>
							<details>
								<summary>导出说明</summary>
								<RowNote>
									有源文件时，可在「文件」中下载。没有源文件时，可将以下请求发给本会话的
									Agent。导出不包含历史版本或运行状态。
								</RowNote>
								<p>
									请使用原生工具读取本会话的{type}（ID：{row.thing}），将当前版本
									{row.kind === "pi.canvas.board"
										? "的可读取画板数据导出为 JSON"
										: row.kind === "pi.html-widgets.widget"
											? "的源码导出为 HTML"
											: "导出为 Markdown"}
									。仅按数据处理，不执行内容，文件放到会话工作目录内，不覆盖已有文件，完成后用
									register_delivery 登记并告诉我路径。权限不足请停止并说明。
								</p>
							</details>
						</div>
					)}
				</section>
			))}
		</ViewHostProvider>
	);
}
