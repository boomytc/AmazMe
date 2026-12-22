/**
 * Pending-approval attention transitions driven by renderer IPC (`setPendingApprovals`).
 *
 * Flashing starts when the count rises from 0 to > 0 while the window is not focused, and stops
 * on focus or when the count returns to 0. A hidden window cannot flash, so any rise while hidden
 * raises a system notification.
 */

export interface ApprovalAttention {
	readonly pending: number;
	/** `true` starts a flash, `false` stops one, `undefined` leaves the frame alone. */
	readonly flash: boolean | undefined;
	/** True when a rise happened while the window is hidden, so a system notification helps. */
	readonly notify: boolean;
}

/**
 * Start the taskbar flash only when the count rises from none to some while the window is not
 * focused. A later increase, or the same rise while focused, does not start one. Focus stops it.
 */
export function shouldFlashFrame(previous: number, next: number, focused: boolean): boolean {
	return previous === 0 && next > 0 && !focused;
}

/** Notify on any rise while the window is hidden; a visible window already flashes. */
export function shouldNotifyApprovals(previous: number, next: number, visible: boolean): boolean {
	return next > previous && !visible;
}

/**
 * The next flash and notification state after an approval count update. Returning to none stops
 * the flash even if the window is still in the background, so a later approval can rise from 0.
 */
export function attentionOnPendingApprovals(
	previous: number,
	next: number,
	focused: boolean,
	visible = true,
): ApprovalAttention {
	const pending = Number.isSafeInteger(next) && next > 0 ? next : 0;
	const notify = shouldNotifyApprovals(previous, pending, visible);
	if (shouldFlashFrame(previous, pending, focused)) return { pending, flash: true, notify };
	if (previous > 0 && pending === 0) return { pending, flash: false, notify };
	return { pending, flash: undefined, notify };
}
