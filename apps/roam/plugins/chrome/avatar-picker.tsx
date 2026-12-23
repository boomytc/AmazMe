// Profile photo controls and a local crop preview. Only Save sends a re-encoded thumbnail to the preference store.

import { Button, Text } from "@earendil-works/elanor-react";
import {
	ConfirmPopover,
	ErrorLine,
	SheetFrame,
	useAction,
	useMessages,
	useSheet,
} from "@earendil-works/pi-roam/v1/web";
import { usePreference } from "@earendil-works/pi-roam/v1/web/preferences";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import styles from "./avatar.module.css";
import { PersonInitial } from "./contract.web.ts";
import { messages } from "./messages.ts";
import { Avatar } from "./preferences.ts";

const TYPES = ["image/png", "image/jpeg", "image/webp"];
const SIZE = 256;

/** The header and profile share the file picker. Only the profile also offers removal. */
export function AvatarPicker({ name, compact = false }: { readonly name: string; readonly compact?: boolean }) {
	const { t } = useMessages(messages);
	const [picture, setPicture] = usePreference(Avatar);
	const input = useRef<HTMLInputElement>(null);
	const button = useRef<HTMLButtonElement>(null);
	const sheet = useSheet();
	const [file, setFile] = useState<File>();
	const label = picture ? t("changeAvatar") : t("uploadAvatar");
	const choose = () => input.current?.click();
	return (
		<div className={compact ? styles.compact : styles.row} data-avatar-picker={compact ? "head" : "profile"}>
			<input
				hidden
				ref={input}
				type="file"
				accept={TYPES.join(",")}
				aria-label={label}
				onChange={(event) => {
					const selected = event.currentTarget.files?.[0];
					event.currentTarget.value = "";
					if (!selected) return;
					setFile(selected);
					sheet.open("avatar", { ended: () => setFile(undefined) });
				}}
			/>
			<button
				type="button"
				ref={button}
				className={styles.picture}
				aria-label={label}
				title={label}
				onClick={choose}
			>
				<PersonInitial name={name} mine />
			</button>
			{compact ? null : (
				<div className={styles.actions}>
					<Button hierarchy="secondary" onClick={choose}>
						{label}
					</Button>
					{!picture ? null : (
						<ConfirmPopover
							act={t("remove")}
							data={{ "data-avatar-confirm": "" }}
							title={t("removeAvatar")}
							text={t("removeAvatarHint")}
							trigger={
								<Button data-avatar-remove="" hierarchy="tertiary">
									{t("remove")}
								</Button>
							}
							onConfirm={async (ctx) => {
								await setPicture("", ctx);
								button.current?.focus();
							}}
						/>
					)}
				</div>
			)}
			{file && sheet.isOpen("avatar") ? (
				<SheetFrame title={t("cropAvatar")} onClose={sheet.close}>
					<AvatarEditor file={file} close={sheet.close} />
				</SheetFrame>
			) : null}
		</div>
	);
}

async function decode(file: File): Promise<ImageBitmap> {
	if (!TYPES.includes(file.type) || file.size > 10 * 1024 * 1024) throw new Error("Unsupported avatar");
	// Do not pass a renamed vector document to the image decoder.
	const bytes = new Uint8Array(await file.slice(0, 12).arrayBuffer());
	const head = String.fromCharCode(...bytes);
	if (
		!(
			head.startsWith("\xff\xd8\xff") ||
			head.startsWith("\x89PNG\r\n\x1a\n") ||
			(head.startsWith("RIFF") && head.endsWith("WEBP"))
		)
	)
		throw new Error("Invalid image");
	const image = await createImageBitmap(file);
	if (image.width * image.height > 40_000_000) {
		image.close();
		throw new Error("Image too large");
	}
	return image;
}

function AvatarEditor({ file, close }: { readonly file: File; readonly close: () => void }) {
	const { t } = useMessages(messages);
	const [image, setImage] = useState<ImageBitmap | null>();
	useEffect(() => {
		let disposed = false;
		let bitmap: ImageBitmap | undefined;
		void decode(file).then(
			(result) => {
				if (disposed) return result.close();
				bitmap = result;
				setImage(result);
			},
			() => {
				if (!disposed) setImage(null);
			},
		);
		return () => {
			disposed = true;
			bitmap?.close();
		};
	}, [file]);
	if (image === null) return <ErrorLine text={t("invalidAvatar")} />;
	return image ? <Crop image={image} close={close} /> : <Text>{t("loadingAvatar")}</Text>;
}

// The centre is in original pixels. Clamping it after each move or zoom keeps the square inside the image.
function Crop({ image, close }: { readonly image: ImageBitmap; readonly close: () => void }) {
	const { t } = useMessages(messages);
	const [, setPicture] = usePreference(Avatar);
	const action = useAction();
	const canvas = useRef<HTMLCanvasElement>(null);
	const drag = useRef<{ id: number; left: number; top: number } | undefined>(undefined);
	const [{ x, y, zoom }, setCrop] = useState({ x: image.width / 2, y: image.height / 2, zoom: 1 });
	const shortest = Math.min(image.width, image.height);
	const side = shortest / zoom;
	const move = (dx: number, dy: number, scale?: number) => {
		setCrop((current) => {
			const size = shortest / current.zoom;
			const next = scale ?? current.zoom;
			const radius = shortest / (2 * next);
			return {
				x: Math.max(radius, Math.min(image.width - radius, current.x - dx * size)),
				y: Math.max(radius, Math.min(image.height - radius, current.y - dy * size)),
				zoom: next,
			};
		});
	};
	const [failed, setFailed] = useState(false);
	useLayoutEffect(() => {
		const ctx = canvas.current?.getContext("2d");
		if (!ctx) return setFailed(true);
		ctx.fillStyle = "white";
		ctx.fillRect(0, 0, SIZE, SIZE);
		ctx.imageSmoothingQuality = "high";
		ctx.drawImage(image, x - side / 2, y - side / 2, side, side, 0, 0, SIZE, SIZE);
	}, [image, side, x, y]);
	const save = async () => {
		const picture = canvas.current?.toDataURL("image/jpeg", 0.85);
		if (!picture?.startsWith("data:image/jpeg;base64,")) return setFailed(true);
		const saved = await action.run((ctx) => setPicture(picture, ctx));
		if (saved.kind === "done") close();
	};
	return (
		<div className={styles.editor}>
			<canvas
				aria-label={t("moveAvatar")}
				className={styles.preview}
				data-base-ui-swipe-ignore=""
				height={SIZE}
				width={SIZE}
				ref={canvas}
				tabIndex={0}
				onPointerDown={(event) => {
					if (!event.isPrimary || event.button !== 0) return;
					event.currentTarget.setPointerCapture(event.pointerId);
					drag.current = { id: event.pointerId, left: event.clientX, top: event.clientY };
				}}
				onLostPointerCapture={() => {
					drag.current = undefined;
				}}
				onPointerMove={(event) => {
					const start = drag.current;
					if (!start || start.id !== event.pointerId || action.pending) return;
					const width = event.currentTarget.getBoundingClientRect().width;
					move((event.clientX - start.left) / width, (event.clientY - start.top) / width);
					start.left = event.clientX;
					start.top = event.clientY;
				}}
				onKeyDown={(event) => {
					if (action.pending) return;
					const step = event.shiftKey ? 0.1 : 0.02;
					switch (event.key) {
						case "ArrowUp":
							move(0, -step);
							break;
						case "ArrowDown":
							move(0, step);
							break;
						case "ArrowLeft":
							move(-step, 0);
							break;
						case "ArrowRight":
							move(step, 0);
							break;
						default:
							return;
					}
					event.preventDefault();
				}}
			/>
			<Text>{t("moveAvatar")}</Text>
			<label className={styles.zoom}>
				{t("zoomAvatar")}
				<input
					type="range"
					min="1"
					max="4"
					step="0.01"
					value={zoom}
					disabled={action.pending}
					onChange={(event) => move(0, 0, event.target.valueAsNumber)}
				/>
			</label>
			<ErrorLine text={failed ? t("invalidAvatar") : action.error} />
			<div className={styles.actions}>
				<Button hierarchy="secondary" disabled={action.pending} onClick={close}>
					{t("cancelAvatar")}
				</Button>
				<Button data-avatar-save="" disabled={failed || action.pending} onClick={save}>
					{t("saveAvatar")}
				</Button>
			</div>
		</div>
	);
}
