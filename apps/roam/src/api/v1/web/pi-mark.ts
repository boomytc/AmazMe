// Keep the v1 PiMark component name and size contract for compatible plugins.
import { createElement } from "react";
import { AMAZME_MARK } from "../shared/amazme-mark.ts";

/** Decorative mark. The surrounding control provides its accessible name. */
export function PiMark({ size }: { readonly size: number }) {
	return createElement(
		"svg",
		{ "aria-hidden": "true", height: size, width: size, viewBox: "0 0 80 80", fill: "currentColor" },
		createElement("path", { d: AMAZME_MARK }),
	);
}
