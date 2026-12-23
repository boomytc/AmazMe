import AppKit

/// Each run carries a UTF-16 range, foreground, background and Ghostty style flags.
struct TerminalStyle: Decodable {
	let runs: [[Int]]
	let offset: Int
	let mouse: Bool
	let arrows: Bool
	@MainActor func paint(_ value: String, _ font: NSFont, _ background: NSColor) -> NSAttributedString {
		let paragraph = NSMutableParagraphStyle()
		paragraph.lineBreakMode = .byClipping
		let height = NSLayoutManager().defaultLineHeight(for: font)
		paragraph.minimumLineHeight = height
		paragraph.maximumLineHeight = height
		let result = NSMutableAttributedString(
			string: value,
			attributes: [.font: font, .foregroundColor: NSColor.labelColor, .paragraphStyle: paragraph, .ligature: 0])
		for r in runs
		where r.count == 5 && r[0] >= 0 && r[1] > 0 && r[1] <= result.length && r[0] <= result.length - r[1] {
			let flags = r[4]
			var fg = r[2] < 0 ? NSColor.labelColor : panelColor(r[2])
			var bg = r[3] < 0 ? background : panelColor(r[3])
			if flags & 32 != 0 { swap(&fg, &bg) }
			var attrs: [NSAttributedString.Key: Any] = [
				.foregroundColor: flags & 4 != 0 ? fg.withAlphaComponent(0.6) : fg
			]
			if r[3] >= 0 || flags & 32 != 0 { attrs[.backgroundColor] = bg }
			if flags & 1 != 0 { attrs[.font] = NSFont.monospacedSystemFont(ofSize: font.pointSize, weight: .bold) }
			if flags & 2 != 0 { attrs[.obliqueness] = 0.18 }
			if flags & 8 != 0 { attrs[.underlineStyle] = NSUnderlineStyle.single.rawValue }
			if flags & 16 != 0 { attrs[.strikethroughStyle] = NSUnderlineStyle.single.rawValue }
			result.addAttributes(attrs, range: NSRange(location: r[0], length: r[1]))
		}
		return result
	}
}
