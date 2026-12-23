// Geometry shared by the host protocol, pointer hit testing and the sandboxed navigation controls.
export const NARROW = 640;
export const titlebar = (width: number) => {
	const compact = width <= NARROW;
	const left = compact ? 90 : 95;
	const arrow = compact ? 32 : 36;
	const home = compact ? 32 : 40;
	const gap = compact ? 4 : 8;
	const height = compact ? 34 : 37;
	// Two capsules with one-pixel outlines and one divider.
	const buttons = 2 * arrow + home + gap + 5;
	return { left, arrow, home, gap, height, buttons, end: left + buttons + 8 };
};
