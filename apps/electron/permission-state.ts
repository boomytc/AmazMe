// One intent belongs to one document and is consumed by the first permission request.
export class PagePermissions {
	private inputAt: number | undefined;
	private pending = false;
	private closed = false;
	private notifications = false;

	input(now: number) {
		if (!this.pending && !this.closed) this.inputAt = now;
	}

	blur() {
		this.inputAt = undefined;
	}

	close() {
		this.closed = true;
		this.blur();
		this.notifications = false;
	}

	allowed(permission: string) {
		return (
			!this.closed &&
			(permission === "clipboard-sanitized-write" || (permission === "notifications" && this.notifications))
		);
	}

	async request(permission: string, now: number, ask: () => Promise<boolean>) {
		const input = this.inputAt;
		this.blur();
		if (this.closed || this.pending || input === undefined || now < input || now - input > 5000) return false;
		this.pending = true;
		try {
			const result = await ask();
			if (this.closed) return false;
			if (permission === "notifications") this.notifications = result;
			return result;
		} catch {
			return false;
		} finally {
			this.pending = false;
		}
	}
}

export function blockedDevice(status: string, camera: boolean) {
	const device = camera ? "摄像头" : "麦克风";
	if (status === "restricted") return `系统限制了${device}的使用。`;
	if (status === "denied") return `请在“系统设置”的“隐私与安全性”中允许 AmazMe 使用${device}。`;
	return undefined;
}
