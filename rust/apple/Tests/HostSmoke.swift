import AppKit
import CryptoKit
import Darwin
import Foundation
import ServiceManagement
import Sparkle

private func require(_ ok: Bool, _ detail: String) {
    if !ok {
        FileHandle.standardError.write(Data("FAIL \(detail)\n".utf8))
        exit(1)
    }
}

// No windows or credentials. The optional installer scenario is restricted
// to a unique synthetic bundle ID, an isolated cache and a loopback feed.
@MainActor
private final class Check: NSObject, SPUUpdaterDelegate, SPUUserDriver {
    let mode: String
    let address: String
    let service: PreviewUpdates
    var entered = false
    var inspected = false
    var found = false
    var responded = false
    var requested = false

    init(_ mode: String, _ address: String, _ service: PreviewUpdates) {
        self.mode = mode
        self.address = address
        self.service = service
    }

    var silent: Bool { mode == "install" || mode == "installer" }
    var scheduled: Bool { mode == "auto" || silent }
    func feedURLString(for updater: SPUUpdater) -> String? { address }
    func allowedChannels(for updater: SPUUpdater) -> Set<String> { service.allowedChannels(for: updater) }

    func updater(_ updater: SPUUpdater, mayPerform updateCheck: SPUUpdateCheck) throws {
        require(updateCheck.rawValue == (scheduled ? 1 : 0), "Wrong update check path")
        require(updater.updateCheckInterval == 86_400, "Expected a daily update interval")
        require(updater.automaticallyDownloadsUpdates == silent, "Wrong download policy")
        try service.updater(updater, mayPerform: updateCheck)
        entered = true
    }

    func updater(_ updater: SPUUpdater, didFindValidUpdate item: SUAppcastItem) {
        require(entered && ["auto", "manual", "download", "install", "installer"].contains(mode), "Unexpected accepted update")
        let enclosure = URL(string: address)?.deletingLastPathComponent().appending(path: "CodeRim-Preview-4.0.0-rust.1-macOS-universal.zip")
        require(item.signingValidationStatus == .succeeded && item.versionString == "40000"
                && item.channel == "rust-preview" && item.fileURL == enclosure, "Unexpected signature or enclosure")
        found = true
    }

    func updater(_ updater: SPUUpdater, shouldProceedWithUpdate item: SUAppcastItem,
                 updateCheck: SPUUpdateCheck) throws {
        // Production must reject the local HTTP fixture. Validate the signed item
        // again with a preview HTTPS origin, without ever contacting that host.
        do {
            try service.updater(updater, shouldProceedWithUpdate: item, updateCheck: updateCheck)
            require(false, "Production admitted a loopback URL")
        } catch let error as CocoaError {
            require(error.code == .fileReadCorruptFile, "Unexpected update refusal")
        }
        guard let archive = item.fileURL else { exit(1) }
        let https = URL(string: "https://fixture.invalid/preview/")?.appending(path: archive.lastPathComponent)
        require(PreviewUpdates.accepts(channel: item.channel, archive: https,
                                       signed: item.signingValidationStatus == .succeeded),
                "Production policy rejected the signed preview")
        inspected = true
    }

    func showUpdateFound(with appcastItem: SUAppcastItem, state: SPUUserUpdateState,
                         reply: @escaping (SPUUserUpdateChoice) -> Void) {
        require(inspected && found && !responded && state.userInitiated == (mode != "auto")
                && state.stage == .notDownloaded, "Unexpected update prompt")
        responded = true
        reply(mode == "download" ? .install : .dismiss)
    }

    func updater(_ updater: SPUUpdater, didFinishUpdateCycleFor check: SPUUpdateCheck, error: (any Error)?) {
        if mode == "installer", error == nil { return }
        require(responded && (mode == "auto" || mode == "manual") && error == nil,
                "Unexpected end of check")
        if mode == "auto" { return } // Wait for the actual rescheduling callback.
        print("PASS Sparkle manual signed appcast, dismissed before download")
        exit(0)
    }

    func updater(_ updater: SPUUpdater, willScheduleUpdateCheckAfterDelay delay: TimeInterval) {
        if mode == "installer" { return }
        require(mode == "auto" && responded && delay == 86_400, "Unexpected automatic schedule")
        print("PASS Sparkle scheduled signed check, dismissed and rescheduled for 86400 seconds")
        exit(0)
    }

    func updater(_ updater: SPUUpdater, willDownloadUpdate item: SUAppcastItem,
                 with request: NSMutableURLRequest) {
        require(inspected && found && !requested && request.url == item.fileURL &&
                ((responded && mode == "download") || (!responded && silent)),
                "Download did not follow the requested policy")
        requested = true
    }

    func updater(_ updater: SPUUpdater, didDownloadUpdate item: SUAppcastItem) {
        require(requested && !service.pendingRestart, "Unexpected download")
        if mode == "installer" { return }
        // Python verifies the exact downloaded bytes, then keeps or swaps
        // the disposable bundle while this old executable is still running.
        FileHandle.standardOutput.write(Data("downloaded\n".utf8))
        let result = readLine()
        require(result == "replaced" || result == "kept", "No fixture result")
        let replaced = result == "replaced"
        let error = NSError(domain: SUSparkleErrorDomain, code: Int(SUError.relaunchError.rawValue))
        require(service.pendingRestart == replaced
                && service.requiresRestart(after: .updates, error: error) == replaced
                && service.perform(5) == (replaced ? -1 : (silent ? 2 : 0)), "Replacement detection or restart policy")
        do {
            try service.updater(updater, mayPerform: .updates)
            require(!replaced, "Old executable accepted another check")
        } catch {
            require(replaced, "Unchanged executable rejected a retry")
        }
        exit(0)
    }

    func updater(_ updater: SPUUpdater, willExtractUpdate item: SUAppcastItem) {
        require(mode == "installer" && requested, "Unexpected installer handoff")
    }

    func updater(_ updater: SPUUpdater, willInstallUpdateOnQuit item: SUAppcastItem,
                 immediateInstallationBlock: @escaping () -> Void) -> Bool {
        require(mode == "installer" && requested && !responded, "Unexpected silent installation")
        // Allow the updater to finish staging, then quit naturally. Only
        // Sparkle's own installer may write the replacement in this scenario.
        DispatchQueue.main.asyncAfter(deadline: .now() + 0.5) {
            print("PASS signed update scheduled to install on quit")
            NSApp.terminate(nil)
        }
        return false
    }

    func showUpdateNotFoundWithError(_ error: any Error, acknowledgement: @escaping () -> Void) {
        let cause = error as NSError
        require(entered && mode == "restart" && cause.domain == SUSparkleErrorDomain
                && cause.code == SUError.noUpdateError.rawValue
                && (cause.userInfo[SPUNoUpdateFoundReasonKey] as? NSNumber)?.intValue
                    == Int(SPUNoUpdateFoundReason.onLatestVersion.rawValue),
                "Replacement did not report itself current")
        print("PASS restarted replacement reports latest version")
        exit(0)
    }

    func updater(_ updater: SPUUpdater, didAbortWithError error: any Error) {
        let cause = error as NSError
        require(entered && mode == "invalid" && cause.domain == SUSparkleErrorDomain
                && cause.code == SUError.appcastParseError.rawValue,
                "Unexpected Sparkle error \(cause.domain) \(cause.code)")
        print("PASS Sparkle refused a changed appcast (\(cause.code))")
        exit(0)
    }

    func showUserInitiatedUpdateCheck(cancellation: @escaping () -> Void) {}
    func showUpdaterError(_ error: any Error, acknowledgement: @escaping () -> Void) { acknowledgement() }
    func show(_ request: SPUUpdatePermissionRequest, reply: @escaping (SUUpdatePermissionResponse) -> Void) {
        require(false, "Unexpected permission request")
    }
    func showUpdateReleaseNotes(with downloadData: SPUDownloadData) { require(false, "Release notes") }
    func showUpdateReleaseNotesFailedToDownloadWithError(_ error: any Error) { require(false, "Release notes") }
    func showDownloadInitiated(cancellation: @escaping () -> Void) {}
    func showDownloadDidReceiveExpectedContentLength(_ expectedContentLength: UInt64) {}
    func showDownloadDidReceiveData(ofLength length: UInt64) {}
    func showDownloadDidStartExtractingUpdate() { require(mode == "installer", "Unexpected extraction") }
    func showExtractionReceivedProgress(_ progress: Double) { require(mode == "installer", "Unexpected extraction") }
    func showReady(toInstallAndRelaunch reply: @escaping (SPUUserUpdateChoice) -> Void) {
        require(false, "Unexpected installation")
    }
    func showInstallingUpdate(withApplicationTerminated terminated: Bool,
                              retryTerminatingApplication: @escaping () -> Void) {
        require(false, "Unexpected installation")
    }
    func showUpdateInstalledAndRelaunched(_ relaunched: Bool, acknowledgement: @escaping () -> Void) {
        require(false, "Unexpected relaunch")
    }
    func dismissUpdateInstallation() {}
}

@main
@MainActor
private struct HostSmoke {
    static func main() throws {
        guard CommandLine.arguments.count > 1 else { exit(64) }
        let mode = CommandLine.arguments[1]
        if mode == "public" {
            let seed = Data(base64Encoded: FileHandle.standardInput.readDataToEndOfFile())!
            let key = try Curve25519.Signing.PrivateKey(rawRepresentation: seed)
            print(key.publicKey.rawRepresentation.base64EncodedString())
            return
        }
        alarm(30)
        let home = URL(fileURLWithPath: FileManager.default.currentDirectoryPath).resolvingSymlinksInPath()
        let caches = try FileManager.default.url(for: .cachesDirectory, in: .userDomainMask,
                                                 appropriateFor: nil, create: false)
        require(caches.resolvingSymlinksInPath().path.hasPrefix(home.path + "/")
                && Bundle.main.bundleIdentifier?.hasPrefix("dev.coderim.synthetic.") == true,
                "Expected a synthetic bundle and isolated cache directory")
        let app = NSApplication.shared
        _ = app.setActivationPolicy(.prohibited)
        app.finishLaunching()
        require(service(0) == -1, "A test bundle may not use the shipping service ABI")
        checkLogin()
        let info = Bundle.main.infoDictionary!
        require(info["CFBundleVersion"] as? String == (mode == "restart" ? "40000" : "1"),
                "Wrong running bundle version")
        require(PreviewUpdates.feed(info) != nil, "Valid feed configuration refused")
        for (key, invalid) in [
            ("SUFeedURL", "http://example.invalid/preview/feed.xml" as Any),
            ("SUFeedURL", "https://example.invalid/feed.xml"),
            ("SUFeedURL", "https://user@example.invalid/preview/feed.xml"),
            ("SUFeedURL", "https://example.invalid/preview/../feed.xml"),
            ("SUFeedURL", "https://example.invalid/preview/feed.xml?extra"),
            ("SUPublicEDKey", "invalid"),
            ("SUVerifyUpdateBeforeExtraction", 1),
            ("SURequireSignedFeed", false),
            ("SUSignedFeedFailureExpirationInterval", 60),
            ("SUAllowsAutomaticUpdates", false),
        ] {
            var mutated = info
            mutated[key] = invalid
            require(PreviewUpdates.feed(mutated) == nil, "Invalid feed configuration \(key)")
        }
        guard let service = PreviewUpdates(bundle: .main),
              let address = CommandLine.arguments.last, let url = URL(string: address),
              url.scheme == "http", url.host == "127.0.0.1", url.port != nil else { exit(65) }
        require(service.responds(to: NSSelectorFromString("feedURLStringForUpdater:")), "Missing feed pin")
        require(service.responds(to: NSSelectorFromString("updater:mayPerformUpdateCheck:error:")), "Missing replacement guard")
        let monitor = Check(mode, address, service)
        try service.start(driver: monitor, delegate: monitor)
        require(service.responds(to: NSSelectorFromString("updater:shouldProceedWithUpdate:updateCheck:error:")),
                "Missing preview-only admission check")
        let initial: Int32 = monitor.silent ? 2 : (mode == "auto" ? 1 : 0)
        require(service.perform(5) == initial, "Initial update preference")
        if !monitor.scheduled {
            require(service.perform(9) == 2 && service.perform(5) == 2 && service.perform(6) == 1
                    && service.perform(7) == 0 && service.perform(5) == 0, "Toggle update preference")
            require(service.perform(4) == 0, "Manual check did not start")
        }
        withExtendedLifetime((service, monitor)) { app.run() }
    }

    static func checkLogin() {
        var status = SMAppService.Status.notRegistered
        var enables = 0
        var disables = 0
        func change(_ enabled: Bool, after: SMAppService.Status) -> Int32 {
            setLoginItem(enabled, status: { status }, register: {
                enables += 1
                status = after
            }, unregister: {
                disables += 1
                status = after
            })
        }
        require(change(true, after: .enabled) == 0 && change(true, after: .enabled) == 0
                && enables == 1, "Login idempotent enable")
        require(change(false, after: .notRegistered) == 0 && change(false, after: .notRegistered) == 0
                && disables == 1, "Login idempotent disable")
        require(change(true, after: .requiresApproval) == 2
                && change(true, after: .enabled) == 2 && enables == 2, "Login approval")
        status = .notRegistered
        require(setLoginItem(true, status: { status }, register: { throw CocoaError(.userCancelled) },
                             unregister: {}) == -1, "Login registration failure")
    }
}
