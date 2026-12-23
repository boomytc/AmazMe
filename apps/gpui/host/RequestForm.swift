import AppKit

/// Return only the chosen option and its fields.
@MainActor enum RequestForm {
	struct Choice: Decodable {
		let id: String
		let name: String
		let field: String
		let apis: [String]?
		let value: String
	}
	struct Review: Decodable {
		struct Renewal: Decodable {
			let workspace: String?
			let lasted: Double
		}
		let options: [Choice]?
		let option: Choice?
		let name: String
		let renewal: Renewal?
	}
	static let minutes = [15, 60, 240, 1440, 10080, 0]
	static func durationIndex(_ milliseconds: Double?) -> Int {
		guard let milliseconds else { return 1 }
		if milliseconds == 0 { return 5 }
		return (0..<5).min {
			abs(Double(minutes[$0]) * 60000 - milliseconds) < abs(Double(minutes[$1]) * 60000 - milliseconds)
		} ?? 1
	}
	static func present(in window: NSWindow, action: String, spec: String, title: String, report: @escaping Report)
		throws
	{
		let review = try JSONDecoder().decode(Review.self, from: Data(spec.utf8))
		let alert = NSAlert()
		alert.messageText = title
		let width = min(380, window.frame.width - 110)
		let scope = NSPopUpButton(frame: .zero, pullsDown: false)
		let duration = NSPopUpButton(frame: .zero, pullsDown: false)
		let name = NSTextField(string: review.name)
		let value = NSTextView()
		let url = NSTextField()
		let api = NSPopUpButton(frame: .zero, pullsDown: false)
		var controls: [(String, NSView, CGFloat)] = []
		var confirm = "创建"
		if action == "grant", let options = review.options, !options.isEmpty {
			for option in options { scope.menu?.addItem(withTitle: option.name, action: nil, keyEquivalent: "") }
			scope.selectItem(at: options.firstIndex(where: { $0.id == review.renewal?.workspace }) ?? 0)
			duration.addItems(withTitles: ["15 分钟", "1 小时", "4 小时", "1 天", "7 天", "直到撤销"])
			duration.selectItem(at: durationIndex(review.renewal?.lasted))
			controls = [("授权范围", scope, 28), ("有效期", duration, 28)]
			confirm = "允许"
		} else if ["make", "compatible"].contains(action), let option = review.option {
			if name.stringValue.isEmpty && option.field != "compatible" { name.stringValue = option.name }
			controls = [("名称", name, 26)]
			switch option.field {
			case "compatible":
				guard let allowed = option.apis, !allowed.isEmpty else { throw CocoaError(.featureUnsupported) }
				let names = [
					"openai-completions": "OpenAI Chat Completions", "openai-responses": "OpenAI Responses",
					"anthropic-messages": "Anthropic Messages", "google-generative-ai": "Google Gemini",
					"mistral-conversations": "Mistral Conversations",
				]
				api.addItems(withTitles: allowed.map { names[$0] ?? $0 })
				name.placeholderString = "默认使用主机名"
				url.placeholderString = "https://"
				url.stringValue = option.value
				controls.append(("接口类型", api, 28))
				controls.append(("服务地址", url, 26))
				confirm = "继续登录"
			case "url":
				url.stringValue = option.value
				url.placeholderString = "https://"
				controls.append(("服务器地址", url, 26))
			case "markdown", "text", "html":
				value.isRichText = false
				value.isAutomaticQuoteSubstitutionEnabled = false
				value.isAutomaticDashSubstitutionEnabled = false
				value.isVerticallyResizable = true
				value.autoresizingMask = [.width]
				value.textContainer?.widthTracksTextView = true
				value.font =
					option.field == "html"
					? .monospacedSystemFont(ofSize: 13, weight: .regular) : .systemFont(ofSize: 14)
				value.string = option.value
				value.setAccessibilityLabel("内容")
				let box = NSScrollView(frame: NSRect(x: 0, y: 0, width: width, height: 120))
				box.hasVerticalScroller = true
				box.autohidesScrollers = true
				value.frame = box.contentView.bounds
				box.documentView = value
				controls.append(("内容", box, 120))
			case "login": confirm = "继续登录"
			case "name": break
			default: throw CocoaError(.featureUnsupported)
			}
		} else {
			throw CocoaError(.featureUnsupported)
		}
		var y = controls.reduce(CGFloat(0)) { $0 + $1.2 + 30 }
		let form = NSView(frame: NSRect(x: 0, y: 0, width: width, height: y))
		for (label, control, height) in controls {
			let caption = NSTextField(labelWithString: label)
			caption.frame = NSRect(x: 0, y: y - 18, width: width, height: 18)
			control.setAccessibilityLabel(label)
			control.frame = NSRect(x: 0, y: y - 21 - height, width: width, height: height)
			form.addSubview(caption)
			form.addSubview(control)
			y -= height + 30
		}
		alert.accessoryView = form
		alert.window.initialFirstResponder = controls.first?.1
		let approve = alert.addButton(withTitle: confirm)
		let cancel = alert.addButton(withTitle: "取消")
		if action == "grant" {
			approve.keyEquivalent = ""
			cancel.keyEquivalent = "\r"
		}
		alert.beginSheetModal(for: window) { answer in
			guard answer == .alertFirstButtonReturn else {
				send(report, 7)
				return
			}
			var reply: [String: Any]
			if let choices = review.options, choices.indices.contains(scope.indexOfSelectedItem),
				minutes.indices.contains(duration.indexOfSelectedItem)
			{
				reply = [
					"choice": choices[scope.indexOfSelectedItem].id, "minutes": minutes[duration.indexOfSelectedItem],
				]
			} else if let option = review.option {
				reply = [
					"choice": option.id, "name": name.stringValue,
					"value": ["url", "compatible"].contains(option.field) ? url.stringValue : value.string,
				]
			} else {
				send(report, 7)
				return
			}
			if let allowed = review.option?.apis, allowed.indices.contains(api.indexOfSelectedItem) {
				reply["api"] = allowed[api.indexOfSelectedItem]
			}
			guard let data = try? JSONSerialization.data(withJSONObject: reply) else {
				send(report, 7)
				return
			}
			send(report, 6, String(decoding: data, as: UTF8.self))
		}
	}
}
