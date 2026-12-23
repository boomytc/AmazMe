import { contextBridge, ipcRenderer } from "electron";
import { INTERACTIVE } from "../roam/plugins/host-bridge/controls.ts";
import { HANDLER, HOST_EVENT } from "../roam/plugins/host-bridge/spec/wire.ts";
import { AMAZME_MARK } from "../roam/src/api/v1/shared/amazme-mark.ts";
import { SIGN_IN_STORAGE, SIGNED_IN_PATH } from "../roam/src/app.ts";

async function authorize() {
	const token = localStorage.getItem(SIGN_IN_STORAGE);
	const options = () => ({ redirect: "error" as const, signal: AbortSignal.timeout(12000) });
	if (token) {
		const result = await fetch(SIGNED_IN_PATH, { ...options(), headers: { authorization: `Bearer ${token}` } });
		if (result.ok) return;
		if (result.status !== 401) throw new Error("Unavailable");
	}
	const secret = await ipcRenderer.invoke("login");
	if (!secret) throw new Error("Unavailable");
	const result = await fetch("/_pi-roam/sign-in/owner/", {
		...options(),
		method: "POST",
		headers: { "Content-Type": "application/json" },
		body: JSON.stringify({ token: secret }),
	});
	if (!result.ok) throw new Error("Unavailable");
	const data = await result.json();
	if (typeof data.token !== "string" || !data.token) throw new Error("Unavailable");
	localStorage.setItem(SIGN_IN_STORAGE, data.token);
}

function navigation() {
	const container = document.createElement("nav");
	container.setAttribute("aria-label", "导航");
	const root = container.attachShadow({ mode: "closed" });
	const sheet = new CSSStyleSheet();
	sheet.replaceSync(`
 :host{position:fixed;inset:0 auto auto 0;width:228px;height:51px;display:flex;align-items:center;gap:7px;padding-left:95px;box-sizing:border-box;z-index:10;app-region:drag;color-scheme:light dark}
 div,button{display:flex;align-items:center;justify-content:center}
 div{border-radius:22px;border:1px solid light-dark(#d8d8d8,#454545);background:light-dark(#f9f9f9,#292929);box-shadow:inset 0 1px light-dark(#fff,#333),0 2px 5px #00000006;app-region:no-drag;overflow:hidden}
 button{background:none;width:36px;height:35px;padding:0;border:0;color:light-dark(#181818,#fafafa);border-radius:18px}
 @media (prefers-reduced-motion:no-preference){button{transition:background-color 110ms ease-out}}
 button:focus-visible{outline:2px solid Highlight;outline-offset:-3px}
 button:hover:enabled{background:light-dark(#e6e6e6,#444)}
 button:active:enabled{background:light-dark(#dadada,#555)}
 button:disabled{opacity:.32}
 div:last-child button{width:40px}
 span{width:1px;height:20px;background:light-dark(#ccc,#555)}
 `);
	root.adoptedStyleSheets = [sheet];
	const history = document.createElement("div");
	const home = document.createElement("div");
	function button(parent: HTMLElement, action: string, title: string, path: string) {
		const el = document.createElement("button");
		el.title = title;
		el.setAttribute("aria-label", title);
		el.innerHTML = `<svg aria-hidden="true" width="16" height="16" viewBox="0 0 80 80">${path}</svg>`;
		el.addEventListener("click", (event) => {
			if (event.isTrusted) ipcRenderer.send("navigate", action);
		});
		parent.append(el);
		return el;
	}
	const arrow = (d: string) =>
		'<path d="' +
		d +
		'" fill="none" stroke="currentColor" stroke-width="8" stroke-linecap="round" stroke-linejoin="round"/>';
	const back = button(history, "back", "后退", arrow("M54 10L24 40L54 70"));
	history.append(document.createElement("span"));
	const forward = button(history, "forward", "前进", arrow("M26 10L56 40L26 70"));
	back.disabled = forward.disabled = true;
	button(home, "home", "首页", `<path fill="currentColor" d="${AMAZME_MARK}"/>`);
	root.append(history, home);
	document.body.append(container);
	ipcRenderer.on("history", (_, prev, next) => {
		back.disabled = !prev;
		forward.disabled = !next;
	});
	// The page reports hit rectangles even for custom title-bar contributions.
	const exclusion = document.createElement("div");
	exclusion.setAttribute("aria-hidden", "true");
	exclusion.style.cssText = "position:fixed;pointer-events:none;app-region:no-drag;z-index:11";
	document.body.append(exclusion);
	ipcRenderer.on("hit", (_, rect) => {
		exclusion.hidden = !rect;
		if (rect)
			Object.assign(exclusion.style, {
				left: `${rect.x}px`,
				top: `${rect.y}px`,
				width: `${rect.width}px`,
				height: `${rect.height}px`,
			});
	});
	const bar = new CSSStyleSheet();
	bar.replaceSync(
		`[data-top-bar],[data-top-bar] *{-webkit-app-region:var(--app-region,no-drag)}
		[data-top-bar] :is(${INTERACTIVE},[draggable=true]){--app-region:no-drag;-webkit-app-region:no-drag}`,
	);
	document.adoptedStyleSheets = [...document.adoptedStyleSheets, bar];
}

if (
	process.isMainFrame &&
	location.protocol === "http:" &&
	process.argv.includes(`--amazme-origin=${location.origin}`)
) {
	if (location.pathname === SIGNED_IN_PATH) {
		void authorize().then(
			() => ipcRenderer.send("authorized", true),
			() => ipcRenderer.send("authorized", false),
		);
	} else {
		// Only a real drag gesture may start a native export. Other drags stay in Chromium.
		let gesture: DragEvent | undefined;
		let carrying = false;
		let timer: number | undefined;
		function finish() {
			carrying = false;
			window.clearTimeout(timer);
		}
		function cancel() {
			finish();
			ipcRenderer.send("cancel-drag");
		}
		window.addEventListener(
			"dragstart",
			(event) => {
				if (!event.isTrusted) return;
				if (carrying) cancel();
				gesture = event;
				window.setTimeout(() => {
					if (gesture === event) gesture = undefined;
				}, 0);
			},
			true,
		);
		function post(value: unknown) {
			if (value && typeof value === "object" && "kind" in value && value.kind === "drag") {
				if (!gesture || gesture.defaultPrevented) return;
				gesture.preventDefault();
				carrying = true;
				timer = window.setTimeout(finish, 30000);
				gesture = undefined;
			}
			ipcRenderer.send("page", value);
		}
		for (const type of ["dragover", "dragleave", "drop"] as const)
			window.addEventListener(
				type,
				(event) => {
					if (!carrying || !event.isTrusted) return;
					if (type === "dragleave" && event.relatedTarget) return;
					event.preventDefault();
					event.stopImmediatePropagation();
					ipcRenderer.send(
						"own-drop",
						type === "dragleave" ? "leave" : type === "dragover" ? "over" : "drop",
						event.clientX,
						event.clientY,
					);
					if (type === "drop") finish();
				},
				true,
			);
		window.addEventListener(
			"mouseup",
			(event) => {
				if (!event.isTrusted || event.button !== 0 || !carrying) return;
				ipcRenderer.send("own-drop", "drop", event.clientX, event.clientY);
				cancel();
			},
			true,
		);
		window.addEventListener(
			"keydown",
			(event) => {
				if (event.isTrusted && carrying && event.key === "Escape") cancel();
			},
			true,
		);
		window.addEventListener(
			"mousemove",
			(event) => {
				if (!event.isTrusted || !carrying) return;
				if (!event.buttons) cancel();
				else ipcRenderer.send("own-drop", "over", event.clientX, event.clientY);
			},
			true,
		);
		window.addEventListener(
			"auxclick",
			(event) => {
				if (!event.isTrusted || event.button < 3 || event.button > 4) return;
				event.preventDefault();
				ipcRenderer.send("navigate", event.button === 3 ? "back" : "forward");
			},
			true,
		);
		// Keep the plugin wire stable. Neither the IPC object nor arbitrary channel names cross the bridge.
		contextBridge.exposeInMainWorld("webkit", {
			messageHandlers: {
				[HANDLER]: { postMessage: post },
				amazmeFiles: { postMessage: (value: unknown) => ipcRenderer.invoke("files", value) },
			},
		});
		ipcRenderer.on("host", (_, detail) => window.dispatchEvent(new CustomEvent(HOST_EVENT, { detail })));
		// A missing SPA route can return HTTP 200. Only recover the initial visit, never redirect later navigation.
		ipcRenderer.once("restoring", (_, route) => {
			const observer = new MutationObserver(check);
			const timer = window.setTimeout(stop, 15000);
			function stop() {
				observer.disconnect();
				window.clearTimeout(timer);
			}
			function check() {
				if (location.pathname + location.search !== route) return stop();
				if (document.querySelector("[data-chrome-plugin-gone],[data-transcript-missing],[data-transcript-denied]")) {
					stop();
					ipcRenderer.send("missing-route");
				}
			}
			observer.observe(document.documentElement, { childList: true, subtree: true });
			check();
		});
		window.addEventListener("DOMContentLoaded", navigation, { once: true });
	}
}
