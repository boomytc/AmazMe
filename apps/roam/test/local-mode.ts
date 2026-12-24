// Select the personal UI when testing a part on its own, or the sharing UI when mounted under Chrome.
import { defineFacet, type PiRoamPrincipal, type PluginFacet } from "@earendil-works/pi-roam/v1";
import { LocalFirstMode } from "@earendil-works/pi-roam/v1/web/things";

export function localMode(enabled: boolean): PluginFacet<PiRoamPrincipal> {
	return {
		name: "test-local-mode",
		facet: defineFacet((_host, self) => {
			self.contribute(LocalFirstMode, enabled);
		}),
	};
}
