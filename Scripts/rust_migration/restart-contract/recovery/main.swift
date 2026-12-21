import AppKit
import Foundation

@MainActor
private final class RecoveryProbe: NSObject, NSApplicationDelegate {
    func applicationDidFinishLaunching(_ notification: Notification) {
        // AppKit presents the alert synchronously. Leave the main dispatch queue
        // available to UI work serviced by the modal event loop.
        RunLoop.main.perform {
            MainActor.assumeIsolated {
                do {
                    try self.run()
                    NSApp.terminate(nil)
                } catch {
                    FileHandle.standardError.write(Data("Recovery fixture failed: \(error)\n".utf8))
                    exit(1)
                }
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

    func recordPendingModal() {
        let window = NSApp.modalWindow
        let controls = window?.contentView.map(readControls) ?? []
        let buttons = controls.compactMap { $0 as? NSButton }
        let hasLater = buttons.contains { $0.title == "Later" }
        record("pending modal: active=\(NSApp.isActive), modal=\(window != nil), visible=\(window?.isVisible == true), views=\(controls.count), buttons=\(buttons.count), later=\(hasLater)")
    }

    func dismiss() {
        guard let modal = NSApp.modalWindow, let view = modal.contentView else { return }
        let controls = readControls(view)
        let buttons = controls.compactMap { $0 as? NSButton }
        guard let later = buttons.first(where: { $0.title == "Later" }) else { return }
        let text = controls.compactMap { ($0 as? NSTextField)?.stringValue }
        observed.append((text + buttons.map(\.title)).filter { !$0.isEmpty }.sorted())
        if !nestedCheck {
            record("observed Later, checking reentrancy")
            nestedCheck = true
            service.checkForUpdates()
            precondition(NSApp.modalWindow === modal && later.window === modal)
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
        let replacement = UpdateService.currentExecutableIdentity()
        precondition(replacement != nil && replacement?.inode != initial?.inode && service.pendingUpdateNeedsRestart)

        record("replacement detected, opening recovery alert")
        let timer = Timer(timeInterval: 0.05, repeats: true) { _ in
            MainActor.assumeIsolated { self.dismiss() }
        }
        let pending = Timer(timeInterval: 2, repeats: false) { _ in
            MainActor.assumeIsolated { self.recordPendingModal() }
        }
        for probe in [timer, pending] {
            RunLoop.main.add(probe, forMode: .common)
            RunLoop.main.add(probe, forMode: .modalPanel)
        }
        defer {
            timer.invalidate()
            pending.invalidate()
        }
        service.checkForUpdates()
        precondition(nestedCheck && observed.count == 1)
        // Later dismisses the prompt while the running process still needs the replacement on disk.
        precondition(NSApp.modalWindow == nil && service.pendingUpdateNeedsRestart)
        precondition(UpdateService.currentExecutableIdentity() == replacement)
        precondition(files.contentsEqual(atPath: original.path, andPath: executable.path))
        let expected = Set(["Restart CodeRim to finish updating", "Restart Now", "Later"])
        precondition(expected.isSubset(of: Set(observed[0])))
        FileHandle.standardOutput.write(try JSONEncoder().encode(observed))
    }
}

MainActor.assumeIsolated {
    let app = NSApplication.shared
    if CommandLine.arguments.dropFirst().elementsEqual(["--alert-init-only"]) {
        guard app.setActivationPolicy(.prohibited), !app.isActive else { exit(2) }
        FileHandle.standardOutput.write(Data("enter".utf8))
        let alert = NSAlert()
        withExtendedLifetime(alert) {
            FileHandle.standardOutput.write(Data(",return".utf8))
            guard !app.isActive, !app.windows.contains(where: { $0.isVisible }) else { exit(3) }
        }
        return
    }
    let delegate = RecoveryProbe()
    app.delegate = delegate
    app.setActivationPolicy(.accessory)
    withExtendedLifetime(delegate) { app.run() }
}
