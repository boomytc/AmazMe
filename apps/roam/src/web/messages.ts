// The base page's own texts (everything that reaches the page is a message): what it says signed out, in a browser too
// old for it, and when no plugin fills its root. The first two have no host and the third no chrome (whose plugins
// follow the reader's language), so they read the first catalog, English.

import { defineMessages } from "@earendil-works/chord";

/** The page's messages, by key. */
export const messages = defineMessages("pi.page", {
	en: {
		signedOut: "Signed out",
		signInHere: "Open your sign-in link to use AmazMe here.",
		ownerLink: "Run ./start.sh server in the AmazMe project folder to get your local sign-in link.",
		tooOld: "This browser is too old for AmazMe",
		updateBrowser: "Open AmazMe in a current Chrome, Safari or Firefox, or update this browser.",
		noRoot: "AmazMe couldn't load the workspace",
		noRootRepair:
			"Check ./start.sh status and the server log in the AmazMe project. After resolving the issue, restart the server and reload this page.",
	},
});
