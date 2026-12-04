import AppKit
import Foundation

@MainActor
private final class RecoveryProbe: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        // Drive the actual updater from the running app, after AppKit has finished launching.
        DispatchQueue.main.async {
            do {
                try self.run()
                NSApp.terminate(nil)
            } catch {
                FileHandle.standardError.write(Data("Recovery fixture failed: \(error)\n".utf8))
                exit(1)
            }
        }
    }

    func record(_ stage: String) {
        FileHandle.standardError.write(Data("Recovery fixture: \(stage)\n".utf8))
    }

    let service = UpdateService.shared
    var observed: [[String]] = []
    var nestedCheck = false

    func readControls(_ view: NSView) -> [NSView] {
        [view] + view.subviews.flatMap(readControls)
    }

    func dismiss() {
        guard let view = NSApp.modalWindow?.contentView else { return }
        let controls = readControls(view)
        let buttons = controls.compactMap { $0 as? NSButton }
        guard let later = buttons.first(where: { $0.title == "Later" }) else { return }
        let text = controls.compactMap { ($0 as? NSTextField)?.stringValue }
        observed.append((text + buttons.map(\.title)).filter { !$0.isEmpty }.sorted())
        if !nestedCheck {
            record("observed Later, checking reentrancy")
            nestedCheck = true
            service.checkForUpdates()
        }
        later.performClick(nil)
    }

    func run() throws {
        guard let identifier = Bundle.main.bundleIdentifier,
              identifier.hasPrefix("dev.coderim.qa.recovery."),
              let executable = Bundle.main.executableURL,
              executable.lastPathComponent == "Probe" else {
            throw CocoaError(.executableLoad)
        }
        record("starting updater after launch")
        service.start()
        precondition(service.isAvailable && !service.automaticallyChecksForUpdates)
        let initial = UpdateService.currentExecutableIdentity()
        precondition(initial != nil && !service.pendingUpdateNeedsRestart)
        let files = FileManager.default
        let original = executable.appendingPathExtension("original")
        try files.moveItem(at: executable, to: original)
        defer {
            try? files.removeItem(at: executable)
            try? files.moveItem(at: original, to: executable)
        }
        precondition(UpdateService.currentExecutableIdentity() == nil && !service.pendingUpdateNeedsRestart)
        try files.createSymbolicLink(at: executable, withDestinationURL: original)
        precondition(UpdateService.currentExecutableIdentity() == initial)
        try files.removeItem(at: executable)
        try files.copyItem(at: original, to: executable)
        precondition(service.pendingUpdateNeedsRestart && UpdateService.currentExecutableIdentity()?.inode != initial?.inode)

        record("replacement detected, opening recovery alert")
        let timer = Timer(timeInterval: 0.05, repeats: true) { _ in
            MainActor.assumeIsolated { self.dismiss() }
        }
        RunLoop.main.add(timer, forMode: .common)
        RunLoop.main.add(timer, forMode: .modalPanel)
        defer { timer.invalidate() }
        service.checkForUpdates()
        precondition(nestedCheck && observed.count == 1)
        let expected = Set(["Restart CodeRim to finish updating", "Restart Now", "Later"])
        precondition(expected.isSubset(of: Set(observed[0])))
        FileHandle.standardOutput.write(try JSONEncoder().encode(observed))
    }
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    let delegate = RecoveryProbe()
    app.delegate = delegate
    app.setActivationPolicy(.accessory)
    withExtendedLifetime(delegate) { app.run() }
}
