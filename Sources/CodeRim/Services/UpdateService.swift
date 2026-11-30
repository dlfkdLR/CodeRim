import AppKit
import CoreFoundation
import Darwin
import Foundation
import Sparkle
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

@MainActor
final class UpdateService: NSObject, SPUUpdaterDelegate {
    static let shared = UpdateService()

    private var updaterController: SPUStandardUpdaterController?
    /// The app executable's file identity captured when the updater started. If it
    /// no longer matches on disk, an update was already applied and only a restart
    /// can pick it up — Sparkle would fail trying to install from the stale image.
    private var launchExecutableIdentity: ExecutableIdentity?
    /// Set while a user-initiated check is in flight, so a background check that
    /// fails never pops an unsolicited modal on this menu-bar app.
    #if CODERIM_RUST_ACCOUNTING
    private var runtime = CRUpdaterRuntime()
    #else
    private var checkIsUserInitiated = false
    private var isPromptingRestart = false
    #endif

    private override init() { super.init() }

    var isAvailable: Bool {
        updaterController != nil || Self.canStartUpdater(bundle: .main)
    }

    var automaticallyChecksForUpdates: Bool {
        updaterController?.updater.automaticallyChecksForUpdates
            ?? (Bundle.main.object(forInfoDictionaryKey: "SUEnableAutomaticChecks") as? Bool ?? false)
    }

    func start() {
        guard updaterController == nil, Self.canStartUpdater(bundle: .main) else { return }
        launchExecutableIdentity = Self.currentExecutableIdentity()
        updaterController = SPUStandardUpdaterController(
            startingUpdater: true,
            updaterDelegate: self,
            userDriverDelegate: nil
        )
    }

    func setAutomaticallyChecksForUpdates(_ enabled: Bool) {
        start()
        updaterController?.updater.automaticallyChecksForUpdates = enabled
    }

    func checkForUpdates() {
        start()
        let replaced = pendingUpdateNeedsRestart
        #if CODERIM_RUST_ACCOUNTING
        let needsPrompt = cr_updater_request(&runtime, replaced)
        #else
        let needsPrompt = replaced
        if !replaced { checkIsUserInitiated = true }
        #endif
        if needsPrompt {
            // A newer build is already on disk from an earlier update. Sparkle
            // cannot install over it from this stale process; a restart is the
            // only thing that helps, so say so instead of failing later.
            promptRestartToFinishUpdate()
            return
        }
        updaterController?.checkForUpdates(nil)
    }

    /// True once a newer build already sits on disk (from an earlier automatic
    /// update) while this older process keeps running.
    var pendingUpdateNeedsRestart: Bool {
        Self.bundleWasReplaced(sinceLaunch: launchExecutableIdentity, current: Self.currentExecutableIdentity())
    }

    // MARK: - SPUUpdaterDelegate

    func updater(_ updater: SPUUpdater, didAbortWithError error: any Error) {
        #if CODERIM_RUST_ACCOUNTING
        let userInitiated = cr_updater_end_check(&runtime)
        #else
        let userInitiated = checkIsUserInitiated
        checkIsUserInitiated = false
        #endif

        // Only take over the failure when we have positive evidence a restart
        // fixes it: a newer build is already on disk and Sparkle aborted an
        // install/relaunch step. Every other abort (no update found, download
        // failure, /Applications not writable, user-cancelled authorization)
        // keeps Sparkle's own message, which is accurate for those.
        let nsError = error as NSError
        guard userInitiated,
              nsError.domain == SUSparkleErrorDomain,
              Self.installFailureCodes.contains(nsError.code),
              pendingUpdateNeedsRestart else { return }

        // Defer past Sparkle's own alert and the rest of this callback so our
        // recovery prompt is the last thing on screen, not a nested modal.
        Task { @MainActor in self.promptRestartToFinishUpdate() }
    }

    func updater(_ updater: SPUUpdater,
                 didFinishUpdateCycleFor updateCheck: SPUUpdateCheck,
                 error: (any Error)?) {
        #if CODERIM_RUST_ACCOUNTING
        _ = cr_updater_end_check(&runtime)
        #else
        checkIsUserInitiated = false
        #endif
    }

    /// `SUSparkleErrorDomain` codes raised while applying an update. On their own
    /// they do not prove a restart helps — `pendingUpdateNeedsRestart` does — but
    /// they scope the takeover to the install phase.
    nonisolated static let installFailureCodes: Set<Int> = [
        Int(SUError.missingInstallerToolError.rawValue),
        Int(SUError.relaunchError.rawValue),
        Int(SUError.installationError.rawValue),
    ]

    // MARK: - Restart recovery

    private func promptRestartToFinishUpdate() {
        #if CODERIM_RUST_ACCOUNTING
        guard cr_updater_begin_prompt(&runtime) else { return }
        defer { cr_updater_end_prompt(&runtime) }
        #else
        guard !isPromptingRestart else { return }
        isPromptingRestart = true
        defer { isPromptingRestart = false }
        #endif

        let alert = NSAlert()
        alert.alertStyle = .informational
        alert.messageText = "Restart CodeRim to finish updating"
        alert.informativeText = "A newer version was downloaded but can't replace CodeRim while it is running. "
            + "Restarting applies it. You can keep using this version until then."
        alert.addButton(withTitle: "Restart Now")
        alert.addButton(withTitle: "Later")

        NSApp.activate(ignoringOtherApps: true)
        guard alert.runModal() == .alertFirstButtonReturn else { return }
        Self.relaunch()
    }

    /// Waits for this process to exit, then reopens the app bundle. The wait is
    /// required because the app forbids a second instance while this one lives,
    /// and is capped so a vetoed quit can't leave the helper spinning.
    private static func relaunch() {
        guard let executablePath = Bundle.main.executableURL?.path,
              FileManager.default.isExecutableFile(atPath: executablePath) else {
            presentManualRestartFallback()
            return
        }

        let task = Process()
        let pid = ProcessInfo.processInfo.processIdentifier
        #if CODERIM_RUST_ACCOUNTING
        let helper = Bundle.main.bundleURL.appendingPathComponent("Contents/Helpers/CodeRimRestart")
        if FileManager.default.isExecutableFile(atPath: helper.path) {
            task.executableURL = helper
            task.arguments = [String(pid)]
        } else {
            // The on-disk app may already have rolled back to a release without this helper.
            configureLegacyRestart(task, pid: pid)
        }
        #else
        configureLegacyRestart(task, pid: pid)
        #endif
        do {
            try task.run()
        } catch {
            presentManualRestartFallback()
            return
        }
        NSApp.terminate(nil)
    }

    private static func configureLegacyRestart(_ task: Process, pid: Int32) {
        let bundlePath = Bundle.main.bundlePath
        let quoted = "'" + bundlePath.replacingOccurrences(of: "'", with: "'\\''") + "'"
        let script = "for _ in $(/usr/bin/seq 1 300); do /bin/kill -0 \(pid) 2>/dev/null || break; /bin/sleep 0.2; done; "
            + "exec /usr/bin/open \(quoted)"

        task.executableURL = URL(fileURLWithPath: "/bin/sh")
        task.arguments = ["-c", script]
    }

    private static func presentManualRestartFallback() {
        let alert = NSAlert()
        alert.alertStyle = .warning
        alert.messageText = "Couldn't restart CodeRim automatically"
        alert.informativeText = "Quit CodeRim and open it again from your Applications folder to finish updating."
        alert.addButton(withTitle: "OK")
        NSApp.activate(ignoringOtherApps: true)
        alert.runModal()
    }

    // MARK: - Executable identity

    struct ExecutableIdentity: Equatable {
        let device: UInt64
        let inode: UInt64
        let modified: Int64
        let size: Int64
    }

    nonisolated static func currentExecutableIdentity() -> ExecutableIdentity? {
        guard let path = Bundle.main.executableURL?.path else { return nil }
        #if CODERIM_RUST_ACCOUNTING
        var file = CRUpdaterFile()
        guard path.withCString({ cr_updater_file($0, &file) }) else { return nil }
        return ExecutableIdentity(device: file.device, inode: file.inode, modified: file.modified, size: file.size)
        #else
        var info = stat()
        guard stat(path, &info) == 0, info.st_mode & S_IFMT == S_IFREG else { return nil }
        return ExecutableIdentity(
            device: UInt64(UInt32(bitPattern: info.st_dev)),
            inode: info.st_ino,
            modified: Int64(info.st_mtimespec.tv_sec),
            size: Int64(info.st_size)
        )
        #endif
    }

    /// Only reports a replacement when both readings are present and differ. A
    /// missing reading (unbundled test host, unreadable path) is never a prompt.
    nonisolated static func bundleWasReplaced(sinceLaunch launchIdentity: ExecutableIdentity?,
                                              current: ExecutableIdentity?) -> Bool {
        guard let launchIdentity, let current else { return false }
        return launchIdentity != current
    }

    // MARK: - Availability

    nonisolated static func canStartUpdater(bundle: Bundle) -> Bool {
        #if CODERIM_RUST_ACCOUNTING
        guard bundle.bundleURL.pathExtension == "app" else { return false }
        return withExtendedLifetime(bundle) {
            cr_updater_allows_bundle(Unmanaged.passUnretained(bundle).toOpaque(), validFeed)
        }
        #else
        return canStartUpdater(bundleURL: bundle.bundleURL, infoDictionary: bundle.infoDictionary ?? [:])
        #endif
    }

    nonisolated static func canStartUpdater(
        bundleURL: URL,
        infoDictionary: [String: Any]
    ) -> Bool {
        #if CODERIM_RUST_ACCOUNTING
        // A Swift Substring can bridge to NSString even when an original String cast would fail.
        guard bundleURL.pathExtension == "app", infoDictionary["SUFeedURL"] is String,
              infoDictionary["SUPublicEDKey"] is String else { return false }
        let info = infoDictionary as NSDictionary
        return withExtendedLifetime(info) {
            cr_updater_allows_dictionary(Unmanaged.passUnretained(info).toOpaque(), validFeed)
        }
        #else
        guard bundleURL.pathExtension == "app",
              let feed = infoDictionary["SUFeedURL"] as? String,
              let feedURL = URL(string: feed),
              feedURL.scheme == "https",
              feedURL.host != nil,
              let publicKey = infoDictionary["SUPublicEDKey"] as? String,
              !publicKey.isEmpty,
              ["SURequireSignedFeed", "SUVerifyUpdateBeforeExtraction"].allSatisfy({ key in
                  guard let value = infoDictionary[key] as? NSNumber else { return false }
                  return CFGetTypeID(value) == CFBooleanGetTypeID() && value.boolValue
              }),
              let expiration = infoDictionary["SUSignedFeedFailureExpirationInterval"] as? NSNumber,
              CFGetTypeID(expiration) != CFBooleanGetTypeID(), expiration.doubleValue == 0 else {
            return false
        }
        return true
        #endif
    }

    #if CODERIM_RUST_ACCOUNTING
    private nonisolated static let validFeed: @convention(c) (UnsafeRawPointer?) -> Bool = { raw in
        guard let raw else { return false }
        let feed = Unmanaged<NSString>.fromOpaque(raw).takeUnretainedValue() as String
        guard let url = URL(string: feed) else { return false }
        return url.scheme == "https" && url.host != nil
    }
    #endif
}
