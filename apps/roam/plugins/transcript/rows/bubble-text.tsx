// A single text container keeps the selection and focused controls intact when line wrapping changes.
// Only the disclosure button mounts and unmounts at the cut.
import { Message } from "@earendil-works/elanor-react";
import {
	type CSSProperties,
	type MouseEvent,
	type ReactNode,
	useCallback,
	useId,
	useLayoutEffect,
	useRef,
	useState,
} from "react";
import { useMessageLabels } from "../message-labels.ts";
import styles from "./bubble-text.module.css";

type Kind = "own" | "report" | "other";
const lines = { own: 5, report: 4, other: 12 };

// The timestamp can wrap onto a line of its own. Near the cutoff, measure the actual
// paragraph contents: a CSS reservation for the timestamp isn't part of a DOM range.
function overLimit(body: HTMLDivElement, limit: number) {
	const line = parseFloat(getComputedStyle(body).lineHeight);
	const height = body.offsetHeight;
	if (!line || height <= (limit + 0.5) * line) return false;
	const last = body.lastElementChild;
	if (height > (limit + 1.5) * line || !(last instanceof HTMLParagraphElement)) return true;
	const range = document.createRange();
	range.selectNodeContents(last);
	const box = body.getBoundingClientRect();
	return range.getBoundingClientRect().bottom - box.top > ((limit + 0.5) * line * box.height) / height;
}

export function BubbleText({
	kind,
	time,
	expand,
	children,
}: {
	kind: Kind;
	time?: string | undefined;
	expand: object | undefined;
	children: ReactNode;
}) {
	const labels = useMessageLabels();
	const id = useId();
	const [long, setLong] = useState(false);
	const [opened, setOpened] = useState(expand !== undefined);
	useLayoutEffect(() => {
		if (expand !== undefined) setOpened(true);
	}, [expand]);
	const viewport = useRef<HTMLDivElement>(null);
	useLayoutEffect(() => {
		const focused = document.activeElement;
		const box = viewport.current;
		if (!long || !box || !focused || !box.contains(focused)) return;
		if (opened) focused.scrollIntoView({ block: "nearest" });
		else if (focused.getBoundingClientRect().bottom > box.getBoundingClientRect().bottom) setOpened(true);
	}, [long, opened]);
	const measure = useCallback(
		(body: HTMLDivElement | null) => {
			if (!body) return;
			const read = () => setLong(overLimit(body, lines[kind]));
			read();
			const observer = new ResizeObserver(read);
			observer.observe(body);
			return () => observer.disconnect();
		},
		[kind],
	);
	const inlineTime = !long && kind !== "report" && time !== undefined;
	const toggle = () => setOpened(!opened);
	function click(event: MouseEvent<HTMLDivElement>) {
		if (event.defaultPrevented || !window.getSelection()?.isCollapsed) return;
		if (event.target instanceof Element && event.target.closest("button,a,[role=button]")) return;
		toggle();
	}
	return (
		<>
			{/* biome-ignore lint/a11y/noStaticElementInteractions lint/a11y/useKeyWithClickEvents: The labelled button below handles keyboard activation. The text is also a pointer shortcut and may contain interactive mentions. */}
			<div
				ref={viewport}
				data-own-text={kind === "own" || undefined}
				data-transcript-agent-output={kind === "report" || undefined}
				data-inline-time={inlineTime || undefined}
				style={inlineTime ? ({ "--bubble-time": JSON.stringify(time) } as CSSProperties) : undefined}
				className={styles.text}
				id={id}
				data-truncated={long ? "" : undefined}
				data-expanded={(long && opened) || undefined}
				data-revealed={expand !== undefined || undefined}
				onClick={long && kind === "own" ? click : undefined}
				onFocus={(event) => {
					if (
						long &&
						!opened &&
						event.target.getBoundingClientRect().bottom > event.currentTarget.getBoundingClientRect().bottom
					)
						setOpened(true);
				}}
			>
				<div className={styles.contents} ref={measure}>
					{children}
				</div>
			</div>
			{long && (
				<Message.Text>
					<button
						className={styles.toggle}
						data-quiet={(kind === "own" && expand === undefined) || undefined}
						type="button"
						aria-controls={id}
						aria-expanded={opened}
						onClick={toggle}
					>
						{opened ? labels.showLess : labels.showMore}
					</button>
				</Message.Text>
			)}
		</>
	);
}
