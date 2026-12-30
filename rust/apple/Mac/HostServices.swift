import AppKit
import CoreFoundation
import Darwin
import Foundation
import ServiceManagement
import Sparkle
import WidgetKit

// AppKit calls these Swift-only SDK entry points on its main thread. No
// preferences, credential data, text or heap allocations cross this ABI.
@MainActor private var updates: PreviewUpdates?

/// Only the explicit Restart Now button uses this path. The helper waits for
/// the old process to release its store lock and never signals any process.
enum PreviewRestart {
    private static let waitAndOpen = """
    remaining=300
    while /bin/ps -p "$1" -o pid= >/dev/null 2>&1; do
        [ "$remaining" -gt 0 ] || exit 1
        remaining=$((remaining - 1))
        /bin/sleep 0.2 || exit 1
    done
    exec /usr/bin/open "$2"
    """

    static func schedule(_ app: URL, pid: Int32,
                         launch: (String, [String], Bool) throws -> Bool = run) -> Bool {
        guard app.isFileURL, app.pathExtension == "app", pid > 0 else { return false }
        do {
            // Verify the actual replacement on disk, not the running image's
            // cached Info.plist. A stable installation cannot be the target.
            let flags = ["--verify", "--deep", "--strict", "--all-architectures",
                         "-R=identifier \"dev.coderim.CodeRim.RustPreview\"", app.path]
            guard try launch("/usr/bin/codesign", flags, true) else { return false }
            // Keep the bundle path out of the script, including quotes and spaces.
            return try launch("/bin/sh", ["-c", waitAndOpen, "coderim-preview", String(pid), app.path], false)
        } catch { return false }
    }

    private static func run(_ tool: String, _ arguments: [String], _ wait: Bool) throws -> Bool {
        let child = Process()
        child.executableURL = URL(fileURLWithPath: tool)
        child.arguments = arguments
        child.standardInput = FileHandle.nullDevice
        child.standardOutput = FileHandle.nullDevice
        child.standardError = FileHandle.nullDevice
        try child.run()
        if !wait { return true }
        child.waitUntilExit()
        return child.terminationReason == .exit && child.terminationStatus == 0
    }
}

@MainActor
func setLoginItem(_ enable: Bool, status: () -> SMAppService.Status,
                  register: () throws -> Void, unregister: () throws -> Void) -> Int32 {
    do {
        if enable {
            if status() == .requiresApproval { return 2 }
            if status() != .enabled { try register() }
            switch status() {
            case .enabled: return 0
            case .requiresApproval: return 2
            default: return -1
            }
        }
        if status() != .notRegistered { try unregister() }
        return status() == .notRegistered ? 0 : -1
    } catch {
        return enable && status() == .requiresApproval ? 2 : -1
    }
}

@MainActor
final class PreviewUpdates: NSObject, SPUUpdaterDelegate, @MainActor SPUStandardUserDriverDelegate {
    private let address: String
    private let executable: URL
    private let identity: Executable
    private var updater: SPUUpdater?
    private var showingRestart = false

    // An LSUIElement has no Dock icon. Signal the existing Rust status item
    // while a scheduled update awaits attention. This needs no notification
    // permission and never requests application activation.
    var supportsGentleScheduledUpdateReminders: Bool { true }
    private var reminder = false

    private func setReminder(_ show: Bool) {
        guard show != reminder else { return }
        reminder = show
        let action = show ? "codeRimUpdateAvailable:" : "codeRimUpdateDismissed:"
        if let delegate = NSApp.delegate {
            _ = NSApp.sendAction(NSSelectorFromString(action), to: delegate, from: self)
        }
    }

    func standardUserDriverWillHandleShowingUpdate(_ handleShowingUpdate: Bool,
                                                    forUpdate update: SUAppcastItem,
                                                    state: SPUUserUpdateState) {
        setReminder(!state.userInitiated)
    }

    func standardUserDriverDidReceiveUserAttention(forUpdate update: SUAppcastItem) {
        setReminder(false)
    }

    func standardUserDriverWillFinishUpdateSession() {
        setReminder(false)
    }

    static func feed(_ info: [String: Any]) -> String? {
        func flag(_ key: String) -> Bool? {
            guard let value = info[key] as? NSNumber,
                  CFGetTypeID(value) == CFBooleanGetTypeID() else { return nil }
            return value.boolValue
        }
        guard let address = info["SUFeedURL"] as? String,
              let url = URL(string: address, encodingInvalidCharacters: false),
              url.scheme == "https", let host = url.host, !host.isEmpty,
              url.user == nil, url.password == nil, url.port == nil,
              url.fragment == nil, url.query == nil, !address.contains("%"),
              url.pathExtension == "xml", url.pathComponents.contains("preview"),
              !url.pathComponents.contains(".."), !url.pathComponents.contains("."),
              let key = info["SUPublicEDKey"] as? String,
              Data(base64Encoded: key)?.count == 32,
              flag("SURequireSignedFeed") == true,
              flag("SUVerifyUpdateBeforeExtraction") == true,
              let expiry = info["SUSignedFeedFailureExpirationInterval"] as? NSNumber,
              CFGetTypeID(expiry) != CFBooleanGetTypeID(), expiry.doubleValue == 0,
              let checks = flag("SUEnableAutomaticChecks"),
              let installs = flag("SUAutomaticallyUpdate"),
              flag("SUAllowsAutomaticUpdates") == true,
              !installs || checks,
              let interval = info["SUScheduledCheckInterval"] as? NSNumber,
              CFGetTypeID(interval) != CFBooleanGetTypeID(), interval.doubleValue == 86_400
        else { return nil }
        return address
    }

    // A copy over the existing file can keep its inode. Also check the
    // filesystem, size and write time before starting another update.
    private struct Executable: Equatable {
        let device: dev_t
        let inode: ino_t
        let bytes: off_t
        let seconds, nanoseconds: Int

        init?(_ url: URL) {
            var info = stat()
            guard lstat(url.path, &info) == 0, info.st_mode & S_IFMT == S_IFREG else { return nil }
            device = info.st_dev
            inode = info.st_ino
            bytes = info.st_size
            seconds = info.st_mtimespec.tv_sec
            nanoseconds = info.st_mtimespec.tv_nsec
        }
    }

    init?(bundle: Bundle) {
        guard bundle.bundleURL.pathExtension == "app",
              let address = Self.feed(bundle.infoDictionary ?? [:]),
              let executable = bundle.executableURL,
              let identity = Executable(executable) else { return nil }
        self.address = address
        self.executable = executable
        self.identity = identity
    }

    var pendingRestart: Bool { Executable(executable).map { $0 != identity } ?? false }

    // Pin the validated feed even if a stale URL was persisted by older Sparkle.
    func feedURLString(for updater: SPUUpdater) -> String? { address }

    func updater(_ updater: SPUUpdater, mayPerform updateCheck: SPUUpdateCheck) throws {
        if Executable(executable) != identity { throw CocoaError(.fileReadUnknown) }
    }

    // Sparkle always includes the unlabelled channel. Check the selected
    // enclosure too, so the stable app cannot cross into the preview bundle.
    func allowedChannels(for updater: SPUUpdater) -> Set<String> { ["rust-preview"] }

    static func accepts(channel: String?, archive: URL?, signed: Bool) -> Bool {
        guard signed, channel == "rust-preview", let archive, archive.scheme == "https",
              let host = archive.host, !host.isEmpty, archive.user == nil, archive.password == nil,
              archive.port == nil, archive.query == nil, archive.fragment == nil else { return false }
        let name = /CodeRim-Preview-[0-9]+\.[0-9]+\.[0-9]+-rust\.[1-9][0-9]*-macOS-universal\.zip/
        return archive.lastPathComponent.wholeMatch(of: name) != nil
    }

    func updater(_ updater: SPUUpdater, shouldProceedWithUpdate item: SUAppcastItem,
                 updateCheck: SPUUpdateCheck) throws {
        guard Executable(executable) == identity,
              Self.accepts(channel: item.channel, archive: item.fileURL,
                           signed: item.signingValidationStatus == .succeeded) else {
            throw CocoaError(.fileReadCorruptFile)
        }
    }

    func requiresRestart(after check: SPUUpdateCheck, error: (any Error)?) -> Bool {
        guard check == .updates, let cause = error as NSError?,
              cause.domain == SUSparkleErrorDomain,
              [SUError.installationError, .missingInstallerToolError, .relaunchError]
                .contains(where: { $0.rawValue == cause.code }) else { return false }
        return pendingRestart
    }

    func updater(_ updater: SPUUpdater, didFinishUpdateCycleFor updateCheck: SPUUpdateCheck,
                 error: (any Error)?) {
        if requiresRestart(after: updateCheck, error: error) {
            // Let Sparkle dismiss its own progress or error UI first.
            Task { @MainActor in self.promptRestart() }
        }
    }

    @discardableResult
    func promptRestart() -> Int32 {
        guard pendingRestart, !showingRestart else { return -1 }
        showingRestart = true
        defer { showingRestart = false }
        let ko = Locale.preferredLanguages.first?.hasPrefix("ko") == true
        let alert = NSAlert()
        alert.messageText = ko ? "CodeRim 시험판을 다시 시작하세요" : "Restart CodeRim Preview"
        alert.informativeText = ko
            ? "앱이 교체되었습니다. 종료한 뒤 새 버전을 열어 업데이트를 확인하세요."
            : "The app has been replaced. Quit and reopen it before checking for updates."
        alert.addButton(withTitle: ko ? "지금 다시 시작" : "Restart Now")
        alert.addButton(withTitle: ko ? "나중에" : "Later")
        guard alert.runModal() == .alertFirstButtonReturn else { return -2 }
        guard pendingRestart, PreviewRestart.schedule(Bundle.main.bundleURL,
                                                       pid: ProcessInfo.processInfo.processIdentifier) else {
            let warning = NSAlert()
            warning.messageText = ko ? "다시 시작하지 못했습니다" : "Could not restart"
            warning.informativeText = ko
                ? "시험판 앱의 설치 상태를 확인한 뒤 직접 다시 실행하세요."
                : "Check the installed preview and reopen it manually."
            warning.runModal()
            return -1
        }
        // Return control to the Rust shell so it can drain confirmed changes
        // and join its workers before the helper reopens this installation.
        NSApp.stop(nil)
        if let event = NSEvent.otherEvent(with: .applicationDefined, location: .zero, modifierFlags: [],
                                          timestamp: 0, windowNumber: 0, context: nil,
                                          subtype: 0, data1: 0, data2: 0) {
            NSApp.postEvent(event, atStart: false)
        }
        return 0
    }

    func start(driver: any SPUUserDriver, delegate: (any SPUUpdaterDelegate)? = nil) throws {
        if updater != nil { return }
        let candidate = SPUUpdater(hostBundle: .main, applicationBundle: .main,
                                   userDriver: driver, delegate: delegate ?? self)
        try candidate.start()
        updater = candidate
    }

    func perform(_ operation: UInt32) -> Int32 {
        guard let updater, Executable(executable) == identity else { return -1 }
        switch operation {
        case 4:
            guard updater.canCheckForUpdates else { return -1 }
            updater.checkForUpdates()
            return 0
        case 5, 6, 7, 9:
            // Operation 5 only reads Sparkle's persisted settings. Mutate both
            // switches on an explicit user action, never on app activation.
            if operation != 5 {
                if operation != 9 { updater.automaticallyDownloadsUpdates = false }
                updater.automaticallyChecksForUpdates = operation != 7
                if operation == 9 { updater.automaticallyDownloadsUpdates = true }
            }
            if !updater.automaticallyChecksForUpdates { return 0 }
            return updater.automaticallyDownloadsUpdates ? 2 : 1
        default:
            return -1
        }
    }
}

@_cdecl("coderim_macos_v1_service")
@MainActor public func service(_ operation: UInt32) -> Int32 {
    guard Bundle.main.bundleIdentifier == "dev.coderim.CodeRim.RustPreview" else { return -1 }
    switch operation {
    case 0:
        // ABI probe does not touch WidgetKit, ServiceManagement or a feed.
        return 1
    case 1:
        WidgetCenter.shared.reloadAllTimelines()
        return 0
    case 2, 3:
        let login = SMAppService.mainApp
        return setLoginItem(operation == 2, status: { login.status },
                            register: { try login.register() }, unregister: { try login.unregister() })
    case 8:
        // Re-read after the user returns from System Settings. Never register
        // an item as a side effect of refreshing the display.
        switch SMAppService.mainApp.status {
        case .enabled: return 1
        case .requiresApproval: return 2
        case .notRegistered: return 0
        default: return -1
        }
    case 4...7, 9:
        if updates == nil {
            guard let candidate = PreviewUpdates(bundle: .main) else { return -1 }
            do {
                try candidate.start(driver: SPUStandardUserDriver(hostBundle: .main, delegate: candidate))
            } catch { return -1 }
            updates = candidate
        }
        guard let updates else { return -1 }
        if operation == 4 && updates.pendingRestart {
            return updates.promptRestart()
        }
        return updates.perform(operation)
    default:
        return -1
    }
}
