// Original 24×18 sprite. Stable colours let the same worker be recognised across tabs.
const colours = ["#ff83b4", "#6e8cff", "#4aefad", "#ffab65", "#af95ff", "#ffe45c", "#42d7cf"];
export function honey(name: string) {
	if (name === "coordinator") return "#ffc555";
	if (/^verif(y|ier)([-_0-9]|$)/.test(name)) return "#698aff";
	let hash = 0;
	for (const c of name) hash = (hash * 31 + c.charCodeAt(0)) >>> 0;
	return colours[hash % colours.length]!;
}
export function Bee({
	name = "coordinator",
	size = 18,
	sleeping = false,
	flying = false,
}: {
	name?: string;
	size?: number;
	sleeping?: boolean;
	flying?: boolean;
}) {
	const color = honey(name);
	const queen = name === "coordinator";
	return (
		<svg
			data-bee={name}
			data-command-icon="original"
			data-message-shape="pill"
			data-flying={flying || undefined}
			width={size}
			height={size * 0.75}
			viewBox="0 0 24 18"
			shapeRendering="crispEdges"
			aria-hidden="true"
		>
			<g fill={queen ? "#412129" : `color-mix(in srgb, ${color} 27%, #080a24)`}>
				<path d="M3 8h2V6h3V5h7v1h3v1h2v2h1v1h2v1h-2v2h-1v1h-2v1h-3v1H7v-1H4v-1H3v-2H2V9h1zM4 4h2v2H4zm2 2h1v2H6z" />
				<path fill={color} d="M4 9h1V8h2V7h4v8H7v-1H5v-1H4zM13 7h3v7h-1v1h-2zM18 8h1v1h1v4h-2z" />
				<path fill="#fff5d7" opacity=".85" d="M5 9h2V8h3v1H8v1H5zm8-1h2v1h-2z" />
				<path
					fill={queen ? "#a13f20" : "#121642"}
					opacity=".37"
					d="M5 13h6v2H7v-1H5zm8 0h3v1h-1v1h-2zm5-1h2v1h-2z"
				/>
				<path d={sleeping ? "M5 11h3v1H5z" : "M6 10h2v2H6z"} />
				<path fill="#ff6a74" d="M8 12h2v1H8z" />
				<g data-wing="" transform={sleeping ? "translate(1 3) scale(1 .58)" : undefined}>
					<path fill="#6682ac" d="M11 6V4h3V2h5v1h1v3h-2v1h-4v1h-3z" />
					<path fill="#c6efff" d="M12 6V5h3V3h4v2h-2v1z" />
					<path fill="white" d="M15 3h3v1h-3z" />
				</g>
				{queen && (
					<>
						<path fill="#d98228" d="M4 2h2v2h1V1h2v3h1V2h2v3h-1v2H5V5H4z" />
						<path fill="#ffe184" d="M4 2h2v2h1V1h2v3h1V2h2v2h-1v1H5V4H4z" />
						<path fill="#ef6269" d="M7 4h2v2H7z" />
					</>
				)}
				{sleeping && !queen && <path fill="#91a4c6" d="M0 1h5v1H4v1H3v1H2v1h3v1H0V5h1V4h1V3h1V2H0z" />}
			</g>
		</svg>
	);
}
