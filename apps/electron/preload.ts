import { contextBridge, ipcRenderer } from "electron";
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
 div{border-radius:22px;border:1px solid light-dark(#d8d8d8,#454545);background:light-dark(#f3f3f3,#292929);box-shadow:inset 0 1px light-dark(#fff,#333);app-region:no-drag;overflow:hidden}
 button{background:none;width:36px;height:35px;padding:0;border:0;color:light-dark(#181818,#fafafa);border-radius:18px}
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
	const bar = new CSSStyleSheet();
	bar.replaceSync(
		"[data-top-bar]{app-region:drag} [data-top-bar] :is(button,a,input,textarea,select,[role],[tabindex],[draggable=true]){app-region:no-drag}",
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
		// Keep the plugin wire stable. Neither the IPC object nor arbitrary channel names cross the bridge.
		contextBridge.exposeInMainWorld("webkit", {
			messageHandlers: {
				[HANDLER]: { postMessage: (value: unknown) => ipcRenderer.send("page", value) },
				amazmeFiles: { postMessage: (value: unknown) => ipcRenderer.invoke("files", value) },
			},
		});
		ipcRenderer.on("host", (_, detail) => window.dispatchEvent(new CustomEvent(HOST_EVENT, { detail })));
		window.addEventListener("DOMContentLoaded", navigation, { once: true });
	}
}
