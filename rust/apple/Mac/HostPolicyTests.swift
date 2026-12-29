// Isolated AppKit service policy tests. No NSApplication, SMAppService calls,
// feed fetches, preference writes, app launches, or signing operations.
import Darwin
import Foundation
import ServiceManagement
import Sparkle

@main
@MainActor
private struct HostPolicyTests {
    static var failed = 0
    static var count = 0

    static func check(_ accepted: Bool, _ label: String) {
        count += 1
        if !accepted {
            failed += 1
            print("FAIL \(label)")
        }
    }

    static func main() throws {
        guard CommandLine.arguments.count == 2 else { exit(64) }
        let root = URL(fileURLWithPath: CommandLine.arguments[1], isDirectory: true)
        check(service(0) == -1, "test host may not use product ABI")
        check(setLoginItem(false, status: { .requiresApproval }, register: {}, unregister: {
            throw CocoaError(.userCancelled)
        }) == -1, "disable failure cannot ask the user to enable login")
        check(setLoginItem(true, status: { .requiresApproval }, register: {
            throw CocoaError(.userCancelled)
        }, unregister: {}) == 2, "existing approval request")
        var status = SMAppService.Status.requiresApproval
        check(setLoginItem(false, status: { status }, register: {}, unregister: {
            status = .notRegistered
        }) == 0, "cancel pending login request")

        let feed = "https://fixture.invalid/preview/appcast.xml"
        let settings: [String: Any] = [
            "SUFeedURL": feed, "SUPublicEDKey": Data(repeating: 3, count: 32).base64EncodedString(),
            "SUEnableAutomaticChecks": false, "SUAutomaticallyUpdate": false,
            "SUAllowsAutomaticUpdates": false, "SURequireSignedFeed": true,
            "SUVerifyUpdateBeforeExtraction": true, "SUSignedFeedFailureExpirationInterval": 0,
        ]
        check(PreviewUpdates.feed(settings) == feed, "valid signed-feed settings")
        var automatic = settings
        automatic["SUEnableAutomaticChecks"] = true
        check(PreviewUpdates.feed(automatic) == feed, "scheduled signed-feed settings")
        for (name, value) in [
            ("SUAllowsAutomaticUpdates", 0 as Any),
            ("SUAutomaticallyUpdate", true),
            ("SUEnableAutomaticChecks", 1),
            ("SUVerifyUpdateBeforeExtraction", 1),
            ("SURequireSignedFeed", false),
            ("SUFeedURL", "https://fixture.invalid/stable/appcast.xml"),
        ] {
            var changed = settings
            changed[name] = value
            check(PreviewUpdates.feed(changed) == nil, "reject mismatched \(name)")
        }

        let app = root.appendingPathComponent("Synthetic macOS host.app")
        let binary = app.appendingPathComponent("Contents/MacOS/Fixture")
        try FileManager.default.createDirectory(at: binary.deletingLastPathComponent(), withIntermediateDirectories: true)
        var info = settings
        info["CFBundleExecutable"] = "Fixture"
        info["CFBundleIdentifier"] = "dev.coderim.synthetic.test"
        info["CFBundlePackageType"] = "APPL"
        let plist = try PropertyListSerialization.data(fromPropertyList: info, format: .xml, options: 0)
        try plist.write(to: app.appendingPathComponent("Contents/Info.plist"), options: .withoutOverwriting)
        try Data("synthetic".utf8).write(to: binary, options: .withoutOverwriting)
        guard let bundle = Bundle(url: app), let monitor = PreviewUpdates(bundle: bundle) else {
            print("FAIL synthetic bundle")
            exit(1)
        }
        let failure = NSError(domain: SUSparkleErrorDomain, code: Int(SUError.installationError.rawValue))
        check(!monitor.pendingRestart, "unmodified bundle")
        check(!monitor.requiresRestart(after: .updates, error: failure), "unchanged build after install failure")
        let file = try FileHandle(forWritingTo: binary)
        try file.write(contentsOf: Data("different synthetic build".utf8))
        try file.close()
        check(monitor.pendingRestart, "existing file was updated in place")
        try Data("another build".utf8).write(to: binary, options: .atomic)
        check(monitor.pendingRestart, "binary replacement")
        check(monitor.requiresRestart(after: .updates, error: failure), "manual install failure after replacement")
        for error in [SUError.missingInstallerToolError, .relaunchError] {
            let reason = NSError(domain: SUSparkleErrorDomain, code: Int(error.rawValue))
            check(monitor.requiresRestart(after: .updates, error: reason), "manual Sparkle relaunch failure")
        }
        check(!monitor.requiresRestart(after: .updatesInBackground, error: failure), "scheduled check stays silent")
        check(!monitor.requiresRestart(after: .updates, error: nil), "successful manual check")
        check(!monitor.requiresRestart(after: .updates, error: CocoaError(.userCancelled)), "cancelled manual check")
        check(monitor.responds(to: NSSelectorFromString("updater:didFinishUpdateCycleForUpdateCheck:error:")),
              "completion callback registered")
        try FileManager.default.removeItem(at: binary)
        check(!monitor.pendingRestart, "missing app is not a newer on-disk build")
        check(monitor.perform(4) == -1, "missing application cannot start a check")
        let replacement = root.appendingPathComponent("Test's CodeRim Preview.app")
        var calls: [String] = []
        check(!PreviewRestart.schedule(replacement, pid: 12) { tool, args, wait in
            calls.append(tool)
            check(wait && args.contains("--verify") && args.contains("--all-architectures")
                  && args.contains("-R=identifier \"dev.coderim.CodeRim.RustPreview\"")
                  && args.last == replacement.path, "verify installed preview identity")
            return false
        } && calls == ["/usr/bin/codesign"], "verification failure leaves the running app intact")
        check(!PreviewRestart.schedule(replacement, pid: 12) { _, _, wait in
            if !wait { throw CocoaError(.fileNoSuchFile) }
            return true
        }, "reopen helper unavailable")
        check(PreviewRestart.schedule(replacement, pid: 12) { tool, args, wait in
            if wait { return true }
            return tool == "/bin/sh" && args.count == 5 && args[3] == "12" && args[4] == replacement.path
                && !args[1].contains(replacement.path) && args[1].contains("exec /usr/bin/open \"$2\"")
        }, "reopen receives a literal path after the process wait")
        print("Updates and login policy · \(count) checks · \(failed) failed")
        if failed > 0 { exit(1) }
    }
}
