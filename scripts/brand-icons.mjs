// Rebuild the checked-in app and web assets with Node and rsvg-convert (librsvg).
import { execFileSync } from "node:child_process";
import { writeFileSync } from "node:fs";
import { AMAZME_MARK } from "../apps/roam/src/api/v1/shared/amazme-mark.ts";

const root = new URL("../apps/", import.meta.url);
const asset = (file) => new URL(file, root);
const mark = (transform) => `<path fill="#fff" transform="${transform}" d="${AMAZME_MARK}"/>`;
const svg = (size, contents) =>
	`<svg xmlns="http://www.w3.org/2000/svg" width="${size}" height="${size}" viewBox="0 0 ${size} ${size}">${contents}</svg>\n`;

// Outlined letters keep the badge independent of installed fonts.
const dev = `<g transform="translate(620 167)">
<rect width="226" height="94" rx="27" fill="#fff"/>
<path fill="#000" fill-rule="evenodd" d="M26 19H48C86 19 86 75 48 75H26ZM40 31V63H47C67 63 67 31 47 31ZM86 19H129V31H100V41H126V52H100V63H129V75H86ZM135 19H151L166 59L181 19H197L175 75H157Z"/>
</g>`;
for (const variant of ["", "Dev"]) {
	const content = mark("translate(192 200) scale(8)") + (variant ? dev : "");
	writeFileSync(asset(`electron/assets/AppIcon${variant}.icon/Assets/amazme.svg`), svg(1024, content));
}

const template=svg(80,mark("translate(0 0)"));
writeFileSync(asset("electron/assets/mark.png"),execFileSync("rsvg-convert",["-w","72","-h","72"],{input:template}));
const icons = "roam/src/web/public/icons/";
const background = '<rect width="80" height="80" fill="#000"/>';
writeFileSync(asset(icons + "favicon.svg"), svg(80, background.replace("/>", ' rx="18"/>') + mark("translate(6 7) scale(.85)")));
for (const [file, size] of [["icon-192", 192], ["icon-512", 512], ["apple-touch-icon", 180]]) {
	const input = svg(80, background + mark("translate(13 14) scale(.675)"));
	const png = execFileSync("rsvg-convert", ["-w", String(size)], { input });
	writeFileSync(asset(icons + file + ".png"), png);
}
