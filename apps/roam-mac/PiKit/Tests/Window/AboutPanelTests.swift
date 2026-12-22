// The About panel's credits (AboutPanel.swift): the copyright line, an empty line, then the License link to Pi's
// repository.

import AppKit
import Testing

@testable import PiKit

@Suite struct AboutPanelTests {
	@Test func theCreditsAreTheCopyrightThenAnEmptyLineThenTheLicenseLink() {
		let credits = AboutPanel.credits(copyright: "Copyright © 2026 AmazingBoom & Earendil Inc.")
		#expect(credits.string == "Copyright © 2026 AmazingBoom & Earendil Inc.\n\nLicense")
		let license = (credits.string as NSString).range(of: "License")
		#expect(
			credits.attribute(.link, at: license.location, effectiveRange: nil) as? URL
				== URL(string: "https://github.com/boomytc/AmazMe/blob/main/LICENSE"))
		#expect(credits.attribute(.link, at: 0, effectiveRange: nil) == nil)
	}
}
