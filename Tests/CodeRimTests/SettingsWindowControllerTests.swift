import AppKit
import Combine
import SwiftUI
import XCTest
@testable import CodeRim

@MainActor
final class SettingsWindowControllerTests: XCTestCase {
    func testSynchronousObserverCanRepeatAndRedirectPendingSelection() {
        let navigation = SettingsNavigation()
        var notifications = 0
        var selections: [String?] = []
        let changes = navigation.objectWillChange.sink {
            notifications += 1
            if notifications == 1 {
                navigation.select(.provider(.codex))
                navigation.setProviderDetail("redirected")
            }
        }
        let routes = navigation.selections.dropFirst().sink {
            selections.append($0.providerDetailID)
        }
        navigation.select(.provider(.codex))
        XCTAssertEqual(notifications, 1)
        XCTAssertEqual(selections, ["redirected"])
        XCTAssertEqual(navigation.category, .providers)
        XCTAssertEqual(navigation.providerDetailID, "redirected")
        withExtendedLifetime((changes, routes)) {}
    }

    func testSelectedProviderPublishesOnlyChangesAndPreservesIdentifierBytes() {
        let navigation = SettingsNavigation()
        var observed: [Data?] = []
        let observation = navigation.selections.dropFirst().sink {
            observed.append($0.providerDetailID.map { Data($0.utf8) })
        }
        navigation.select(.category(.usage))
        navigation.setProviderDetail("")
        navigation.setProviderDetail("")
        navigation.setProviderDetail("é")
        navigation.setProviderDetail("e\u{301}")
        navigation.select(.category(.usage))
        XCTAssertEqual(observed, [Data(), Data("é".utf8), Data("e\u{301}".utf8), nil])
        withExtendedLifetime(observation) {}
    }

    func testSettingsUseTheFullSizeGlassWindowWithSidebarVisibleAndHidden() async throws {
        _ = NSApplication.shared
        let fixture = try SettingsWindowFixture()
        defer { fixture.remove() }
        let controller = SettingsWindowController()
        controller.configure(environment: fixture.environment)
        defer { controller.closeSettingsForTesting() }
        controller.present(selecting: .category(.notch))
        let host = try XCTUnwrap(controller.settingsContentViewControllerForTesting?.view)
        let window = try XCTUnwrap(host.window)
        for sidebar in [NavigationSplitViewVisibility.all, .detailOnly] {
            controller.settingsSidebarVisibilityForTesting = sidebar
            try await settle(window)
            for scroll in descendants(of: NSScrollView.self, in: host) where !(scroll.documentView is NSOutlineView) {
                scroll.contentView.scroll(to: NSPoint(x: 0, y: 200))
                scroll.reflectScrolledClipView(scroll.contentView)
            }
            try await settle(window)
            // The window is the rounded, full-size-content glass window: the sidebar floats inset
            // and panes scroll under the translucent titlebar, which keeps rows legible by
            // insetting the resting content below it rather than by clipping at the toolbar.
            XCTAssertTrue(window.styleMask.contains(.fullSizeContentView))
            XCTAssertTrue(window.titlebarAppearsTransparent)
            let viewport = try XCTUnwrap(host.subviews.first)
            XCTAssertEqual(viewport.frame.size.height, host.bounds.height, accuracy: 1)
            for scroll in descendants(of: NSScrollView.self, in: host) where !(scroll.documentView is NSOutlineView) {
                // Either as a scroll inset or as padding inside the content, the first line at rest sits
                // below the titlebar.
                let inset = scroll.contentView.contentInsets.top + scroll.safeAreaInsets.top
                if inset <= 0 {
                    scroll.contentView.scroll(to: .zero); scroll.reflectScrolledClipView(scroll.contentView)
                    try await settle(window)
                    let titlebarBottom = window.contentLayoutRect.maxY
                    let marker = try XCTUnwrap(descendants(of: NSView.self, in: scroll).first { $0.identifier == SettingsContentTopMarker.identifier },
                                               "The pane has no content marker")
                    let top = marker.convert(marker.bounds, to: nil).maxY
                    XCTAssertLessThanOrEqual(top, titlebarBottom + 0.5, "Resting content must start below the titlebar")
                }
            }
            if let directory = ProcessInfo.processInfo.environment["CODERIM_LAYOUT_CAPTURE_DIR"] {
                let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                host.cacheDisplay(in: host.bounds, to: bitmap)
                let folder = URL(fileURLWithPath: directory, isDirectory: true)
                try FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
                try bitmap.representation(using: .png, properties: [:])?.write(to:
                    folder.appendingPathComponent("notch-scrolled-\(sidebar == .all ? "sidebar" : "detail").png"))
            }
        }
    }

    func testProviderDestinationsSurviveRequestsBeforeAndWithinProviders() {
        let navigation = SettingsNavigation()
        navigation.select(.provider(.claude))
        XCTAssertEqual(navigation.category, .providers)
        XCTAssertEqual(navigation.providerDetailID, "claude")
        navigation.select(.provider(.codex))
        XCTAssertEqual(navigation.providerDetailID, "codex")
        navigation.select(.notchProvider(id: "gemini"))
        XCTAssertEqual(navigation.providerDetailID, "gemini")
        navigation.select(.category(.providers))
        XCTAssertNil(navigation.providerDetailID)
        navigation.select(.provider(.claude))
        navigation.select(.category(.usage))
        XCTAssertNil(navigation.providerDetailID)
    }

    func testEveryCategoryStaysVisibleWhenSwitchingResizingAndReopening() async throws {
        // Mouse users see scrollers that take layout space; check the layout as they see it.
        UserDefaults.standard.setVolatileDomain(["AppleShowScrollBars": "Always"], forName: UserDefaults.argumentDomain)
        defer { UserDefaults.standard.removeVolatileDomain(forName: UserDefaults.argumentDomain) }
        _ = NSApplication.shared
        let fixture = try SettingsWindowFixture()
        defer { fixture.remove() }
        let controller = SettingsWindowController()
        defer { controller.closeSettingsForTesting() }
        controller.configure(environment: fixture.environment)
        controller.present()
        let host = try XCTUnwrap(controller.settingsContentViewControllerForTesting?.view)
        let window = try XCTUnwrap(host.window)

        for dark in [false, true] {
            window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
            for size in [NSSize(width: 840, height: 560), NSSize(width: 980, height: 680),
                         NSSize(width: 1200, height: 800)] {
                window.setContentSize(size)
                for category in SettingsCategory.allCases {
                    controller.present(selecting: .category(category))
                    try await settle(window)
                    let context = "\(category.title), \(size), dark=\(dark)"
                    XCTAssertEqual(window.title, category.title, context)
                    let split = try XCTUnwrap(descendants(of: NSSplitView.self, in: host).first)
                    let splitFrame = split.convert(split.bounds, to: host)
                    XCTAssertTrue(host.bounds.insetBy(dx: -1, dy: -1).contains(splitFrame),
                                  "\(context): split \(splitFrame) exceeds viewport \(host.bounds)")
                    let sidebar = try XCTUnwrap(descendants(of: NSOutlineView.self, in: host).first)
                    XCTAssertEqual(sidebar.numberOfRows, SettingsCategory.allCases.count, context)
                    for row in 0..<sidebar.numberOfRows {
                        let frame = sidebar.convert(sidebar.rect(ofRow: row), to: nil)
                        XCTAssertTrue(window.contentLayoutRect.contains(frame),
                                      "\(context): sidebar row \(row) is clipped: \(frame)")
                    }
                    for scroll in descendants(of: NSScrollView.self, in: host) {
                        XCTAssertLessThanOrEqual(scroll.documentView?.bounds.width ?? 0,
                                                 scroll.contentSize.width + 1, context)
                    }
                    if let captureDir = ProcessInfo.processInfo.environment["CODERIM_LAYOUT_CAPTURE_DIR"] {
                        let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                        host.cacheDisplay(in: host.bounds, to: bitmap)
                        let dir = URL(fileURLWithPath: captureDir, isDirectory: true)
                        try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                        try bitmap.representation(using: .png, properties: [:])?.write(to:
                            dir.appendingPathComponent("window-\(category.rawValue)-\(Int(size.width))-\(dark ? "dark" : "light").png"))
                    }
                }
            }
        }

        controller.closeSettingsForTesting()
        controller.present(selecting: .category(.usage))
        try await settle(window)
        XCTAssertTrue(controller.isSettingsWindowVisible)
        XCTAssertTrue(host === controller.settingsContentViewControllerForTesting?.view)
        XCTAssertEqual(window.title, "Usage")
    }

    private func settle(_ window: NSWindow) async throws {
        // Let SwiftUI commit navigation, toolbar and List updates to AppKit.
        for _ in 0..<4 {
            try await Task.sleep(for: .milliseconds(25))
            window.layoutIfNeeded()
            window.contentView?.layoutSubtreeIfNeeded()
        }
    }

    private func descendants<T: NSView>(of type: T.Type, in view: NSView) -> [T] {
        ((view as? T).map { [$0] } ?? []) + view.subviews.flatMap { descendants(of: type, in: $0) }
    }

    private func makeEnvironment() -> SettingsEnvironment {
        SettingsEnvironment(
            limitStore: AccountLimitStore(provider: SettingsTestLimitProvider(), pollingInterval: nil)
        )
    }

    func testSettingsWindowKeepsOneContentControllerAcrossPresentations() {
        _ = NSApplication.shared
        let controller = SettingsWindowController()
        defer { controller.closeSettingsForTesting() }
        controller.configure(environment: makeEnvironment())

        controller.present()
        let first = controller.settingsContentViewControllerForTesting
        controller.present()
        XCTAssertTrue(first === controller.settingsContentViewControllerForTesting)
    }

    func testSettingsWindowTitleHasNoProviderSuffix() {
        _ = NSApplication.shared
        let controller = SettingsWindowController()
        defer { controller.closeSettingsForTesting() }
        controller.configure(environment: makeEnvironment())

        controller.present()
        let window = controller.settingsContentViewControllerForTesting?.view.window
        window?.layoutIfNeeded()
        let title = window?.title ?? ""
        // The provider-scoped "— Claude Code" suffix is gone; the title is either the
        // default or the selected pane name, never a per-provider window.
        XCTAssertFalse(title.contains("—"))
        XCTAssertFalse(title.contains("Claude Code"))
        XCTAssertTrue(["CodeRim Settings", "Usage", "General"].contains(title), title)
    }

    func testSettingsWindowBecomesVisibleAndCanReopen() {
        _ = NSApplication.shared
        let controller = SettingsWindowController()
        defer { controller.closeSettingsForTesting() }
        controller.configure(environment: makeEnvironment())

        controller.present()
        XCTAssertTrue(controller.isSettingsWindowVisible)
        XCTAssertTrue(controller.settingsWindowIsResizableForTesting)
        XCTAssertEqual(
            controller.settingsWindowMinimumContentSizeForTesting,
            NSSize(width: 840, height: 560)
        )
        XCTAssertGreaterThanOrEqual(controller.settingsWindowContentSizeForTesting?.width ?? 0, 840)
        XCTAssertGreaterThanOrEqual(controller.settingsWindowContentSizeForTesting?.height ?? 0, 560)
        let firstContentController = controller.settingsContentViewControllerForTesting

        controller.closeSettingsForTesting()
        XCTAssertFalse(controller.isSettingsWindowVisible)

        controller.present()
        XCTAssertTrue(controller.isSettingsWindowVisible)
        XCTAssertTrue(firstContentController === controller.settingsContentViewControllerForTesting)
    }
}

/// Real window tests run SwiftUI tasks. Give them empty sources and a temporary
/// database so opening Usage cannot import the developer's session history.
@MainActor
private struct SettingsWindowFixture {
    let root: URL
    let suite: String
    let defaults: UserDefaults
    let environment: SettingsEnvironment

    init() throws {
        root = FileManager.default.temporaryDirectory.appendingPathComponent(UUID().uuidString)
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        suite = "CodeRim.SettingsWindowTests.\(UUID().uuidString)"
        defaults = try XCTUnwrap(UserDefaults(suiteName: suite))
        defaults.set("manual", forKey: "refreshMode")
        defaults.set(false, forKey: "claudeEnabled")
        defaults.set(false, forKey: "profileSyncEnabled")
        let codex = CodexUsageCollector(database: try SQLiteDatabase(url: root.appendingPathComponent("codex.sqlite")), roots: [])
        let claude = CodexUsageCollector(database: try SQLiteDatabase(url: root.appendingPathComponent("claude.sqlite")),
                                        roots: [], provider: .claude)
        environment = SettingsEnvironment(
            codexStore: UsageStore(automaticallyRefresh: false, collector: codex, defaults: defaults),
            claudeStore: UsageStore(provider: .claude, automaticallyRefresh: false, collector: claude, defaults: defaults),
            limitStore: AccountLimitStore(provider: SettingsTestLimitProvider(), defaults: defaults, pollingInterval: nil),
            claude: ClaudeIntegrationStore(defaults: defaults, automaticallyRefresh: false),
            profileStore: ProfileUsageStore(defaults: defaults, allowsAccountTotals: false),
            codexAccounts: AccountLayoutFixture.emptyStore()
        )
    }

    func remove() {
        environment.codexStore.stopAutomaticRefresh()
        environment.claudeStore.stopAutomaticRefresh()
        defaults.removePersistentDomain(forName: suite)
        try? FileManager.default.removeItem(at: root)
    }
}

private struct SettingsTestLimitProvider: AccountLimitProviding {
    func readLimits() async throws -> AccountLimitsSnapshot {
        throw AccountLimitError.trustedAppServerNotFound
    }
}
