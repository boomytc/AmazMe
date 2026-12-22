// The pi-roam command the app runs to ask about this Mac's Pis (`pi-roam list --json`, ThisMacSource.swift: Pi Roam
// owns what a Pi is). A Release app runs its runtime copy's pi-roam with the copy's Node: the copy the start of the Pi
// makes (RuntimeCopies.swift), made when first needed. A Debug build carries no payload: it runs its checkout's
// `apps/roam/src/bin.ts` from source with Node >= 26.15.1, checking `AMAZME_NODE` / `PI_ROAM_NODE`, then Homebrew and
// system Node candidates before falling back to the login shell's `PATH` (LoginEnvironment.swift). It knows its
// checkout from its Info.plist's `PiCheckout`, which only a Debug build sets (Config/App.xcconfig): the build, not a
// mode, says where its sources are, and a Release app carries none.
//
// Every run is bounded (ChildProcess.swift), from the home folder. A Release app's pi-roam runs in the app's own
// environment: a list starts no program, and the login shell (a second, the person's profile) is not worth reading per
// refresh. A Debug build reads it once, for its Node, and keeps it for the run. Its probes of the file system (the
// checkout's pi-roam, the Node candidates) run off the main actor.
//
// Every pi-roam the app runs, this one and the start's (LocalPi.swift), has `HOME` set to the app's home folder
// (`piRoamEnvironment`): the app finds the default Pi under `URL.homeDirectory`, which `CFFIXED_USER_HOME` moves, while
// pi-roam reads `HOME`, which the app's and the login shell's environments keep at the real one. So both agree on where
// this Mac's Pis are, also for an app given a home of its own (the UI tests' temporary home).

import Darwin
import Foundation

/// Why pi-roam could not be run.
enum PiRoamCommandError: Error, Equatable {
	/// The app has neither a payload nor a checkout.
	case noPiRoam
	/// The checkout has no `apps/roam/src/bin.ts`.
	case noCheckout(URL)
	/// No Node: none on the login shell's `PATH`, none of Homebrew's.
	case noNode
}

/// The pi-roam command the app runs, other than the start's.
@MainActor
final class PiRoamCommand {
	/// Which pi-roam it is.
	enum Program {
		/// The runtime copy's pi-roam of the bundle's payload `payload`, its copies `copies`.
		case runtime(payload: URL, copies: RuntimeCopies)
		/// The pi-roam of the checkout at the folder given, from source.
		case checkout(URL)
		/// None.
		case none
	}

	/// Which pi-roam it is.
	let program: Program
	/// The home folder pi-roam runs with and from: the app's (`URL.homeDirectory`).
	private let home: URL
	/// Known Node locations probed before `PATH` so an older `PATH` Node does not shadow Node >= 26.15.1.
	private let preferredNodes: [URL]
	/// The login shell's environment, for a checkout's Node.
	private let environment: @Sendable () async -> [String: String]
	/// A checkout's Node and the environment it runs in, once found.
	private var node: (url: URL, environment: [String: String])?

	/// The pi-roam `program` names, run with `home` as its home folder.
	///
	/// A checkout's runs with `AMAZME_NODE` / `PI_ROAM_NODE`, else the first candidate in `preferredNodes` or `PATH`
	/// meeting Node >= 26.15.1, else the first executable candidate found.
	init(
		_ program: Program, home: URL = .homeDirectory, preferredNodes: [URL] = PiRoamCommand.preferredNodes,
		environment: @escaping @Sendable () async -> [String: String] = { await LoginEnvironment.read() }
	) {
		self.program = program
		self.home = home
		self.preferredNodes = preferredNodes
		self.environment = environment
	}

	/// The oldest Node version AmazMe requires (`apps/roam/src/minimum-node.ts`).
	nonisolated static let minimumNodeVersion: (major: Int, minor: Int, patch: Int) = (26, 15, 1)

	/// Homebrew's Node on Apple silicon, the Macs the app runs on.
	nonisolated static let homebrewNode = URL(filePath: "/opt/homebrew/bin/node")

	/// Preferred Node locations probed before bare `PATH` lookup.
	nonisolated static let preferredNodes: [URL] = [
		URL(filePath: "/opt/homebrew/opt/node@26/bin/node"),
		homebrewNode,
		URL(filePath: "/usr/local/bin/node"),
	]

	/// The app's pi-roam: the runtime copy's of the bundle's payload `payload` (its copies `copies`), else the checkout
	/// the Info.plist of `bundle` names (`PiCheckout`, a Debug build's), else none.
	static func forApp(payload: URL?, copies: RuntimeCopies, bundle: Bundle) -> PiRoamCommand {
		if let payload { return PiRoamCommand(.runtime(payload: payload, copies: copies)) }
		// A trust boundary of a kind: the bundle's Info.plist, empty in a Release build.
		guard let path = bundle.object(forInfoDictionaryKey: "PiCheckout") as? String, !path.isEmpty else {
			return PiRoamCommand(.none)
		}
		return PiRoamCommand(.checkout(URL(filePath: path, directoryHint: .isDirectory).standardizedFileURL))
	}

	/// Runs pi-roam with `arguments` to its end, at most `deadline`, from its home folder, its output kept.
	///
	/// Throws when there is no pi-roam to run, its copy or Node cannot be had, or it cannot start.
	func run(_ arguments: [String], deadline: Duration) async throws -> ChildOutcome {
		let (executable, command, environment) = try await resolved()
		return try await ChildProcess.run(
			executable, command + arguments, environment: environment, directory: home, keepOutput: true,
			deadline: deadline)
	}

	/// The program to run, the arguments that name pi-roam, and the environment.
	private func resolved() async throws -> (URL, [String], [String: String]) {
		switch program {
		case .runtime(let payload, let copies):
			let copy = try await copies.copy(of: payload)
			return (
				copy.node, [copy.roam.path(percentEncoded: false)],
				piRoamEnvironment(ProcessInfo.processInfo.environment, home: home)
			)
		case .checkout(let checkout):
			let bin = checkout.appending(path: "apps/roam/src/bin.ts", directoryHint: .notDirectory)
			guard await Self.exists(bin) else { throw PiRoamCommandError.noCheckout(checkout) }
			let node = try await checkoutNode()
			let flags = ["--conditions=source", "--disable-warning=ExperimentalWarning"]
			return (
				node.url, flags + [bin.path(percentEncoded: false)], piRoamEnvironment(node.environment, home: home)
			)
		case .none:
			throw PiRoamCommandError.noPiRoam
		}
	}

	/// The Node a Debug build runs pi-roam with (`node(in:preferred:)`) and the login shell's environment: found once,
	/// looked for again while there is none.
	private func checkoutNode() async throws -> (url: URL, environment: [String: String]) {
		if let node { return node }
		let environment = await environment()
		guard let url = await Self.node(in: environment, preferred: preferredNodes) else {
			throw PiRoamCommandError.noNode
		}
		node = (url, environment)
		return (url, environment)
	}

	/// Whether a file is at `url`: off the caller's actor (`@concurrent`), as every probe of the file system.
	@concurrent private static func exists(_ url: URL) async -> Bool {
		FileManager.default.fileExists(atPath: url.path(percentEncoded: false))
	}

	/// Resolves Node for a checkout run.
	///
	/// Checks `AMAZME_NODE` then `PI_ROAM_NODE` first; next checks `preferred` then `PATH` for the first executable
	/// whose `--version` is >= `minimumNodeVersion`; otherwise falls back to the first executable candidate found.
	@concurrent private static func node(in environment: [String: String], preferred: [URL]) async -> URL? {
		for key in ["AMAZME_NODE", "PI_ROAM_NODE"] {
			if let override = environment[key], !override.isEmpty {
				let url = URL(filePath: override)
				if isExecutable(url) { return url }
			}
		}
		let onPath = (environment["PATH"] ?? "").split(separator: ":").map {
			URL(filePath: String($0), directoryHint: .isDirectory).appending(path: "node")
		}
		var seen: Set<String> = []
		var candidates: [URL] = []
		for url in preferred + onPath {
			let key = url.standardizedFileURL.path(percentEncoded: false)
			guard seen.insert(key).inserted, isExecutable(url) else { continue }
			candidates.append(url)
		}
		for candidate in candidates {
			if await meetsMinimumNode(candidate) { return candidate }
		}
		return candidates.first
	}

	/// Whether `url --version` reports a Node version >= `minimumNodeVersion`.
	@concurrent private static func meetsMinimumNode(_ url: URL) async -> Bool {
		guard
			let outcome = try? await ChildProcess.run(
				url, ["--version"], keepOutput: true, deadline: .seconds(5)),
			outcome.end == .exited(0),
			let version = parseNodeVersion(String(decoding: outcome.output, as: UTF8.self))
		else { return false }
		return version >= minimumNodeVersion
	}

	/// Parses `node --version` output (e.g. `v26.15.1\n`) into `(major, minor, patch)`.
	nonisolated static func parseNodeVersion(_ output: String) -> (major: Int, minor: Int, patch: Int)? {
		let trimmed = output.trimmingCharacters(in: .whitespacesAndNewlines)
		let bare = trimmed.hasPrefix("v") ? trimmed.dropFirst() : trimmed[...]
		let parts = bare.split(separator: ".", maxSplits: 2)
		guard parts.count == 3,
			let major = Int(parts[0]),
			let minor = Int(parts[1]),
			let patch = Int(parts[2].prefix { $0.isNumber })
		else { return nil }
		return (major, minor, patch)
	}

	/// Whether `url` is a regular file this user may run, links followed: a folder named `node` (nvm's
	/// `versions/node`) or a socket with execute bits is none, as a shell's `command -v` skips them.
	nonisolated private static func isExecutable(_ url: URL) -> Bool {
		let path = url.path(percentEncoded: false)
		var info = stat()
		// `stat` follows links: the type is the file's at the end of them.
		guard stat(path, &info) == 0, info.st_mode & S_IFMT == S_IFREG else { return false }
		return access(path, X_OK) == 0
	}
}

/// `environment` with `HOME` the home folder `home` (the app's, `URL.homeDirectory`), without its trailing slash, for
/// a pi-roam the app runs: pi-roam finds this Mac's Pis under `HOME`, the app under its home folder.
func piRoamEnvironment(_ environment: [String: String], home: URL = .homeDirectory) -> [String: String] {
	var path = home.path(percentEncoded: false)
	while path.count > 1, path.hasSuffix("/") { path.removeLast() }
	var environment = environment
	environment["HOME"] = path
	return environment
}
