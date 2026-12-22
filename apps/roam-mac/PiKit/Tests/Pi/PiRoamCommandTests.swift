// The pi-roam command the app runs to list this Mac's Pis (PiRoamCommand.swift), on a payload the test makes
// (StandInRuntime, Support/StandInRuntime.swift), whose stand-in Node acts as `pi-roam list --json`: a Release app runs
// its runtime copy's pi-roam with the copy's Node, in the app's own environment, from the home folder, its output kept;
// a Debug build runs its checkout's `apps/roam/src/bin.ts` from source with `AMAZME_NODE` / `PI_ROAM_NODE`, else the
// first candidate in preferred locations or login shell `PATH` meeting Node >= 26.15.1 (skipping older Node versions,
// folders and sockets), in that environment, read once; every pi-roam runs with its home folder (the app's) as `HOME`;
// a checkout without Pi Roam fails, and so does no Node, which is looked for again; with neither payload nor checkout
// there is no pi-roam; the app's pi-roam is its payload's, else its Info.plist's `PiCheckout`, else none.

import Darwin
import Foundation
import Testing

@testable import PiKit

@Suite(.timeLimit(.minutes(1))) @MainActor struct PiRoamCommandTests {
	/// The home folder as a program's working directory says it.
	static var home: String {
		let home = URL.homeDirectory.path(percentEncoded: false)
		return home.hasSuffix("/") ? String(home.dropLast()) : home
	}

	/// A checkout in the folder of `fixture`, with Pi Roam's command if `withPiRoam`.
	private static func checkout(in fixture: StandInRuntime, withPiRoam: Bool = true) throws -> URL {
		let checkout = fixture.folder.appending(path: "checkout", directoryHint: .isDirectory)
		let src = checkout.appending(path: "apps/roam/src", directoryHint: .isDirectory)
		try FileManager.default.createDirectory(at: src, withIntermediateDirectories: true)
		if withPiRoam { try Data().write(to: src.appending(path: "bin.ts")) }
		return checkout
	}

	/// A tiny stand-in `node` script in `folder` that prints `version` for `--version` and delegates `list --json` to
	/// `fixture.listing`, recording its run in `fixture.record`.
	private static func fakeNode(in folder: URL, version: String, fixture: StandInRuntime) throws -> URL {
		try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
		let url = folder.appending(path: "node")
		let script = """
			#!/bin/sh
			if [ "$1" = --version ]; then echo \(version); exit 0; fi
			printf '%s %s\\n' "$0" "$*" >> '\(fixture.record.path)'
			exec /bin/cat '\(fixture.listing.path)'
			"""
		try Data(script.utf8).write(to: url)
		try #require(chmod(url.path(percentEncoded: false), 0o755) == 0)
		return url
	}

	@Test func aReleaseAppRunsItsRuntimeCopysPiRoamInItsOwnEnvironmentFromTheHomeFolder() async throws {
		let fixture = try StandInRuntime()
		defer { fixture.done() }
		try Data(#"{"v":1,"pis":[]}"#.utf8).write(to: fixture.listing)
		let reads = Counter()
		let roam = PiRoamCommand(.runtime(payload: fixture.payload, copies: RuntimeCopies(root: fixture.root))) {
			reads.add()
			return ["PATH": "/usr/bin:/bin", "PI_TEST_MARK": "login"]
		}
		let outcome = try await roam.run(["list", "--json"], deadline: .seconds(30))
		#expect(outcome.end == .exited(0))
		#expect(String(decoding: outcome.output, as: UTF8.self) == #"{"v":1,"pis":[]}"#)
		let copy = fixture.root.appending(path: try #require(fixture.copies.first), directoryHint: .isDirectory)
		let node = copy.appending(path: "node/bin/node").path(percentEncoded: false)
		let command = copy.appending(path: StandInRuntime.roam).path(percentEncoded: false)
		#expect(fixture.runs == ["\(node) \(command) list --json|cwd=\(Self.home)|mark="])
		#expect(reads.count == 0, "the login shell not read")
	}

	@Test func aDebugBuildRunsItsCheckoutsPiRoamWithTheLoginShellsNodeReadOnce() async throws {
		let fixture = try StandInRuntime()
		defer { fixture.done() }
		try Data(#"{"v":1,"pis":[]}"#.utf8).write(to: fixture.listing)
		let checkout = try Self.checkout(in: fixture)
		let reads = Counter()
		let path = "/nowhere:\(fixture.payload.appending(path: "node/bin").path(percentEncoded: false)):/usr/bin:/bin"
		let roam = PiRoamCommand(.checkout(checkout), preferredNodes: []) {
			reads.add()
			return ["PATH": path, "PI_TEST_MARK": "login"]
		}
		for _ in 0..<2 {
			let outcome = try await roam.run(["list", "--json"], deadline: .seconds(30))
			#expect(outcome.end == .exited(0))
		}
		let node = fixture.payload.appending(path: "node/bin/node").path(percentEncoded: false)
		let bin = checkout.appending(path: "apps/roam/src/bin.ts").path(percentEncoded: false)
		let run =
			"\(node) --conditions=source --disable-warning=ExperimentalWarning \(bin) list --json"
			+ "|cwd=\(Self.home)|mark=login"
		#expect(fixture.runs == ["\(node) --version", run, run])
		#expect(reads.count == 1, "the login shell read once")
	}

	@Test func everyPiRoamRunsWithItsHomeFolderAsHome() async throws {
		// The app finds the default Pi under its home folder (`CFFIXED_USER_HOME` moves it), Pi Roam under `HOME`: a
		// login shell's HOME elsewhere is not Pi Roam's. A home of the test's own, for both programs: the one given,
		// not the app's.
		let fixture = try StandInRuntime()
		defer { fixture.done() }
		let home = fixture.folder.appending(path: "home", directoryHint: .isDirectory)
		try FileManager.default.createDirectory(at: home, withIntermediateDirectories: false)
		try Data(#"{"v":1,"pis":[]}"#.utf8).write(to: fixture.listing)
		let checkout = try Self.checkout(in: fixture)
		let path = "\(fixture.payload.appending(path: "node/bin").path(percentEncoded: false)):/usr/bin:/bin"
		let login = ["PATH": path, "HOME": "/elsewhere"]
		let programs: [PiRoamCommand.Program] = [
			.checkout(checkout), .runtime(payload: fixture.payload, copies: RuntimeCopies(root: fixture.root)),
		]
		for program in programs {
			let outcome = try await PiRoamCommand(program, home: home, preferredNodes: []) { login }.run(
				["list", "--json"], deadline: .seconds(30))
			#expect(outcome.end == .exited(0))
		}
		let given = String(home.path(percentEncoded: false).dropLast())
		#expect(fixture.homes == [given, given])
	}

	@Test func aCheckoutWithoutPiRoamFails() async throws {
		let fixture = try StandInRuntime()
		defer { fixture.done() }
		let checkout = try Self.checkout(in: fixture, withPiRoam: false)
		let roam = PiRoamCommand(.checkout(checkout), preferredNodes: []) { ["PATH": "/usr/bin:/bin"] }
		await #expect(throws: PiRoamCommandError.noCheckout(checkout)) {
			try await roam.run(["list"], deadline: .seconds(30))
		}
	}

	/// What a `node` on the PATH before the real one is.
	enum NotNode: CaseIterable {
		case folder, socket
	}

	@Test(arguments: NotNode.allCases)
	func aFolderOrASocketNamedNodeOnThePathIsNoNode(_ notNode: NotNode) async throws {
		// nvm's `versions/node` on the PATH, and a socket with execute bits, are no Node.
		let fixture = try StandInRuntime()
		defer { fixture.done() }
		try Data(#"{"v":1,"pis":[]}"#.utf8).write(to: fixture.listing)
		let first = fixture.folder.appending(path: "first", directoryHint: .isDirectory)
		try FileManager.default.createDirectory(at: first, withIntermediateDirectories: true)
		let node = first.appending(path: "node").path(percentEncoded: false)
		switch notNode {
		case .folder:
			try FileManager.default.createDirectory(atPath: node, withIntermediateDirectories: false)
		case .socket:
			let fd = try Self.boundSocket(at: node)
			defer { close(fd) }
			try #require(chmod(node, 0o755) == 0)
		}
		let bin = fixture.payload.appending(path: "node/bin").path(percentEncoded: false)
		let roam = PiRoamCommand(.checkout(try Self.checkout(in: fixture)), preferredNodes: []) {
			["PATH": "\(first.path(percentEncoded: false)):\(bin):/usr/bin:/bin"]
		}
		let outcome = try await roam.run(["list", "--json"], deadline: .seconds(30))
		#expect(outcome.end == .exited(0))
		let listRuns = fixture.runs.filter { $0.contains(" list --json") }
		#expect(listRuns.count == 1 && listRuns.allSatisfy { $0.hasPrefix("\(bin)/node ") }, "\(fixture.runs)")
	}

	@Test func aLinkToNodeOnThePathIsNode() async throws {
		let fixture = try StandInRuntime()
		defer { fixture.done() }
		try Data(#"{"v":1,"pis":[]}"#.utf8).write(to: fixture.listing)
		let links = fixture.folder.appending(path: "links", directoryHint: .isDirectory)
		try FileManager.default.createDirectory(at: links, withIntermediateDirectories: true)
		try FileManager.default.createSymbolicLink(
			at: links.appending(path: "node"), withDestinationURL: fixture.payload.appending(path: "node/bin/node"))
		let roam = PiRoamCommand(.checkout(try Self.checkout(in: fixture)), preferredNodes: []) {
			["PATH": "\(links.path(percentEncoded: false)):/usr/bin:/bin"]
		}
		let outcome = try await roam.run(["list", "--json"], deadline: .seconds(30))
		#expect(outcome.end == .exited(0))
		let link = links.appending(path: "node").path(percentEncoded: false)
		let listRuns = fixture.runs.filter { $0.contains(" list --json") }
		#expect(listRuns.count == 1 && listRuns.allSatisfy { $0.hasPrefix("\(link) ") }, "\(fixture.runs)")
	}

	/// A Unix socket bound at `path`, its descriptor.
	private static func boundSocket(at path: String) throws -> Int32 {
		let fd = socket(AF_UNIX, SOCK_STREAM, 0)
		try #require(fd >= 0)
		var address = sockaddr_un()
		address.sun_family = sa_family_t(AF_UNIX)
		let bytes = Array(path.utf8)
		try #require(bytes.count < MemoryLayout.size(ofValue: address.sun_path))
		withUnsafeMutableBytes(of: &address.sun_path) { buffer in
			for (index, byte) in bytes.enumerated() { buffer[index] = byte }
		}
		let bound = withUnsafePointer(to: &address) {
			$0.withMemoryRebound(to: sockaddr.self, capacity: 1) {
				bind(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size))
			}
		}
		try #require(bound == 0)
		return fd
	}

	@Test func aPathWithoutNodeRunsPreferredNode() async throws {
		let fixture = try StandInRuntime()
		defer { fixture.done() }
		try Data(#"{"v":1,"pis":[]}"#.utf8).write(to: fixture.listing)
		let homebrew = fixture.payload.appending(path: "node/bin/node")
		let roam = PiRoamCommand(.checkout(try Self.checkout(in: fixture)), preferredNodes: [homebrew]) {
			["PATH": "/usr/bin:/bin"]
		}
		let outcome = try await roam.run(["list", "--json"], deadline: .seconds(30))
		#expect(outcome.end == .exited(0))
		let node = homebrew.path(percentEncoded: false)
		let listRuns = fixture.runs.filter { $0.contains(" list --json") }
		#expect(listRuns.count == 1 && listRuns.allSatisfy { $0.hasPrefix("\(node) ") }, "\(fixture.runs)")
		#expect(PiRoamCommand.homebrewNode == URL(filePath: "/opt/homebrew/bin/node"))
		#expect(PiRoamCommand.preferredNodes.contains(PiRoamCommand.homebrewNode))
	}

	@Test func prefersNodeMeetingMinimumVersionOverOlderNodeOnPath() async throws {
		let fixture = try StandInRuntime()
		defer { fixture.done() }
		try Data(#"{"v":1,"pis":[]}"#.utf8).write(to: fixture.listing)
		let oldDir = fixture.folder.appending(path: "node22", directoryHint: .isDirectory)
		let newDir = fixture.folder.appending(path: "node26", directoryHint: .isDirectory)
		_ = try Self.fakeNode(in: oldDir, version: "v22.24.0", fixture: fixture)
		let newNode = try Self.fakeNode(in: newDir, version: "v26.15.1", fixture: fixture)
		let roam = PiRoamCommand(.checkout(try Self.checkout(in: fixture)), preferredNodes: []) {
			["PATH": "\(oldDir.path(percentEncoded: false)):\(newDir.path(percentEncoded: false)):/usr/bin:/bin"]
		}
		let outcome = try await roam.run(["list", "--json"], deadline: .seconds(30))
		#expect(outcome.end == .exited(0))
		#expect(
			fixture.runs.count == 1 && fixture.runs[0].hasPrefix("\(newNode.path(percentEncoded: false)) "),
			"\(fixture.runs)")
	}

	@Test func honorsAmazMeNodeAndPiRoamNodeOverridesFirst() async throws {
		let fixture = try StandInRuntime()
		defer { fixture.done() }
		try Data(#"{"v":1,"pis":[]}"#.utf8).write(to: fixture.listing)
		let amazmeDir = fixture.folder.appending(path: "amazme-node", directoryHint: .isDirectory)
		let piRoamDir = fixture.folder.appending(path: "pi-roam-node", directoryHint: .isDirectory)
		let preferredDir = fixture.folder.appending(path: "preferred-node", directoryHint: .isDirectory)
		let amazmeNode = try Self.fakeNode(in: amazmeDir, version: "v26.15.1", fixture: fixture)
		let piRoamNode = try Self.fakeNode(in: piRoamDir, version: "v26.15.1", fixture: fixture)
		let preferredNode = try Self.fakeNode(in: preferredDir, version: "v26.15.1", fixture: fixture)
		let checkout = try Self.checkout(in: fixture)

		let first = PiRoamCommand(.checkout(checkout), preferredNodes: [preferredNode]) {
			[
				"AMAZME_NODE": amazmeNode.path(percentEncoded: false),
				"PI_ROAM_NODE": piRoamNode.path(percentEncoded: false),
				"PATH": "/usr/bin:/bin",
			]
		}
		#expect(try await first.run(["list", "--json"], deadline: .seconds(30)).end == .exited(0))
		#expect(fixture.runs.last?.hasPrefix("\(amazmeNode.path(percentEncoded: false)) ") == true)

		let second = PiRoamCommand(.checkout(checkout), preferredNodes: [preferredNode]) {
			["PI_ROAM_NODE": piRoamNode.path(percentEncoded: false), "PATH": "/usr/bin:/bin"]
		}
		#expect(try await second.run(["list", "--json"], deadline: .seconds(30)).end == .exited(0))
		#expect(fixture.runs.last?.hasPrefix("\(piRoamNode.path(percentEncoded: false)) ") == true)
	}

	@Test func parsesNodeVersionStrings() {
		#expect(PiRoamCommand.parseNodeVersion("v26.15.1\n").map { [$0.major, $0.minor, $0.patch] } == [26, 15, 1])
		#expect(PiRoamCommand.parseNodeVersion("22.24.0").map { [$0.major, $0.minor, $0.patch] } == [22, 24, 0])
		#expect(
			PiRoamCommand.parseNodeVersion("v27.0.0-nightly").map { [$0.major, $0.minor, $0.patch] } == [27, 0, 0])
		#expect(PiRoamCommand.parseNodeVersion("not-a-version") == nil)
	}

	@Test func noNodeFailsAndNodeIsLookedForAgain() async throws {
		let fixture = try StandInRuntime()
		defer { fixture.done() }
		try Data(#"{"v":1,"pis":[]}"#.utf8).write(to: fixture.listing)
		let tools = fixture.folder.appending(path: "tools", directoryHint: .isDirectory)
		try FileManager.default.createDirectory(at: tools, withIntermediateDirectories: true)
		let roam = PiRoamCommand(
			.checkout(try Self.checkout(in: fixture)), preferredNodes: [fixture.folder.appending(path: "no-node")]
		) {
			["PATH": "\(tools.path(percentEncoded: false)):/usr/bin:/bin"]
		}
		await #expect(throws: PiRoamCommandError.noNode) {
			try await roam.run(["list", "--json"], deadline: .seconds(30))
		}
		try FileManager.default.copyItem(
			at: fixture.payload.appending(path: "node/bin/node"), to: tools.appending(path: "node"))
		let outcome = try await roam.run(["list", "--json"], deadline: .seconds(30))
		#expect(outcome.end == .exited(0))
	}

	@Test func withNeitherPayloadNorCheckoutThereIsNoPiRoam() async throws {
		let roam = PiRoamCommand(.none)
		await #expect(throws: PiRoamCommandError.noPiRoam) {
			try await roam.run(["list", "--json"], deadline: .seconds(30))
		}
	}

	@Test func theAppsPiRoamIsItsPayloadsElseItsInfoPlistsCheckoutElseNone() throws {
		let folder = try temporaryDirectory()
		defer { try? FileManager.default.removeItem(at: folder) }
		let copies = RuntimeCopies(root: folder.appending(path: "copies"))
		let payload = folder.appending(path: "payload", directoryHint: .isDirectory)
		/// A bundle whose Info.plist holds `info`.
		func bundle(_ name: String, _ info: [String: String]) throws -> Bundle {
			let bundle = folder.appending(path: "\(name).app", directoryHint: .isDirectory)
			let contents = bundle.appending(path: "Contents", directoryHint: .isDirectory)
			try FileManager.default.createDirectory(at: contents, withIntermediateDirectories: true)
			try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
				.write(to: contents.appending(path: "Info.plist"))
			return try #require(Bundle(url: bundle))
		}
		let checkout = try bundle("checkout", ["PiCheckout": "/Users/x/pi/apps/roam-mac/../.."])
		let program = PiRoamCommand.forApp(payload: payload, copies: copies, bundle: checkout).program
		guard case .runtime(let found, let foundCopies) = program else {
			Issue.record("a payload's pi-roam is its copy's, not \(program)")
			return
		}
		#expect(found == payload)
		#expect(foundCopies === copies)
		let fromCheckout = PiRoamCommand.forApp(payload: nil, copies: copies, bundle: checkout).program
		guard case .checkout(let folder) = fromCheckout else {
			Issue.record("a checkout's pi-roam is its checkout's, not \(fromCheckout)")
			return
		}
		#expect(folder.path(percentEncoded: false) == "/Users/x/pi/", "standardized")
		for empty in [try bundle("empty", ["PiCheckout": ""]), try bundle("none", [:])] {
			let program = PiRoamCommand.forApp(payload: nil, copies: copies, bundle: empty).program
			guard case .none = program else {
				Issue.record("no checkout named, no pi-roam, not \(program)")
				continue
			}
		}
	}
}

/// A count other threads add to.
final class Counter: @unchecked Sendable {
	private let lock = NSLock()
	private var value = 0

	var count: Int { lock.withLock { value } }

	func add() {
		lock.withLock { value += 1 }
	}
}
