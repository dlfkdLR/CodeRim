// A release-only synthetic entry point for measuring the original panel.
// Do not launch CodeRimApp, install a status item, connect an account, start
// the updater, or create the regular stores.
import AppKit
import Darwin

@main
@MainActor
struct PanelReference {
    static func main() {
        guard ProcessInfo.processInfo.environment["CODERIM_SYNTHETIC_PANEL"] == "1" else { exit(64) }
        alarm(1_800)
        let app = NSApplication.shared
        _ = app.setActivationPolicy(.accessory)
        app.finishLaunching()
        let controller = NotchWindowController(mouseLocation: { CGPoint(x: -1_000_000, y: -1_000_000) })
        controller.model.edge = .right
        controller.model.isExpanded = false
        controller.model.snapshots = [ProviderSnapshot(
            id: "codex", displayName: "Codex", glyph: .openai,
            fidelity: .official, status: .ok,
            windows: [LimitWindow(id: "session", label: "Session", usedFraction: 0.6)],
            headlineID: "session"
        )]
        controller.show()
        guard let content = controller.panelContentViewForTesting,
              let panel = content.window, panel.isVisible, content.bounds.width > 0,
              controller.liveObserverCountForTesting.cursorPoll else { exit(65) }
        panel.ignoresMouseEvents = true
        content.layoutSubtreeIfNeeded()
        panel.display()
        // Keep its normal timers running without a persistent overlay.
        panel.alphaValue = 0
        FileHandle.standardOutput.write(Data("READY\n".utf8))
        withExtendedLifetime(controller) { app.run() }
        controller.stop()
    }
}
