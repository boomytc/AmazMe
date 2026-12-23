import AppKit
import WebKit

/// Both hosts run exactly the same local scene.
///
/// No credential or workspace is used here.
@MainActor
final class Workload: NSObject, WKScriptMessageHandler {
	let mode: String
	let host: String
	private var ready = 0.0
	private var hostMs = 0.0
	private func elapsed(_ usage: rusage_info_v6) -> Double {
		var tb = mach_timebase_info_data_t()
		mach_timebase_info(&tb)
		return Double(mach_absolute_time() - usage.ri_proc_start_abstime) * Double(tb.numer) / Double(tb.denom) / 1e6
	}
	func hostReady() {
		hostMs = elapsed(sample())
	}
	private var startEnergy: UInt64 = 0
	private var viewport = [Int]()
	init(_ host: String, _ mode: String) {
		self.host = host
		self.mode = mode
		super.init()
		DispatchQueue.main.asyncAfter(deadline: .now() + 30) { exit(2) }
	}
	func html(in dir: URL) throws -> String {
		precondition(mode == "light" || mode == "dark")
		let tokens = try String(contentsOf: dir.appending(path: "design.json"), encoding: .utf8)
		let text = try String(contentsOf: dir.appending(path: "scene.html"), encoding: .utf8)
		return text.replacingOccurrences(of: "DESIGN", with: tokens).replacingOccurrences(of: "MODE", with: "'\(mode)'")
	}
	private func sample() -> rusage_info_v6 {
		var usage = rusage_info_v6()
		let result = withUnsafeMutablePointer(to: &usage) { pointer in
			pointer.withMemoryRebound(to: rusage_info_t?.self, capacity: 1) {
				proc_pid_rusage(getpid(), RUSAGE_INFO_V6, $0)
			}
		}
		guard result == 0 else { exit(4) }
		return usage
	}
	func userContentController(_ controller: WKUserContentController, didReceive message: WKScriptMessage) {
		guard message.frameInfo.isMainFrame, let body = message.body as? [String: Any] else { exit(3) }
		if body["phase"] as? String == "error" {
			print(body)
			exit(8)
		}
		let usage = sample()
		if body["phase"] as? String == "ready" {
			ready = elapsed(usage)
			startEnergy = usage.ri_energy_nj
			viewport = [body["width"] as? Int ?? 0, body["height"] as? Int ?? 0]
			return
		}
		guard hostMs > 0, ready > hostMs, viewport[1] == 672, [460, 1100].contains(viewport[0]),
			let scroll = body["scroll"] as? [Double], scroll.count == 120,
			let edit = body["edit"] as? [Double], edit.count == 40,
			body["rows"] as? Int == 1000, body["files"] as? Int == 500, body["reached"] as? Bool == true
		else { exit(5) }
		let row: [String: Any] = [
			"host": host, "mode": mode, "viewport": viewport, "hostReadyMs": hostMs, "firstFrameMs": ready,
			"scrollP95Ms": scroll.sorted()[113], "editP95Ms": edit.sorted()[37],
			"hostMiB": Double(usage.ri_phys_footprint) / 1_048_576,
			"hostEnergyNJ": usage.ri_energy_nj > startEnergy ? usage.ri_energy_nj - startEnergy : NSNull() as Any,
		]
		guard let data = try? JSONSerialization.data(withJSONObject: row, options: .sortedKeys) else { exit(6) }
		FileHandle.standardOutput.write(data + Data([10]))
		exit(0)
	}
}
