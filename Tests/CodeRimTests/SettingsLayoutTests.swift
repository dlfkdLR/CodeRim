import AppKit
import ScreenCaptureKit
import SwiftUI
import XCTest
@testable import CodeRim

@MainActor
final class SettingsLayoutTests: XCTestCase {
    // The minimum window width minus the widest sidebar and its divider.
    private let size = NSSize(width: 579, height: 560)

    func testEverySettingsPaneFitsWithoutHorizontalClippingInBothAppearances() throws {
        _ = NSApplication.shared
        let captureDir = ProcessInfo.processInfo.environment["CODERIM_LAYOUT_CAPTURE_DIR"]

        for dark in [false, true] {
            for pane in SettingsPane.allCases {
                let name = "settings-\(pane.id)-\(dark ? "dark" : "light")"
                let host = NSHostingView(rootView:
                    SettingsPaneHarness(pane: pane)
                        .frame(width: size.width, height: size.height)
                        .environmentObject(makeEnvironment(claudeConnected: true))
                        .environmentObject(makeConnectedClaude())
                        .environment(\.colorScheme, dark ? .dark : .light)
                )
                host.sizingOptions = []
                let window = NSWindow(contentRect: NSRect(origin: .zero, size: size),
                                      styleMask: [.borderless], backing: .buffered, defer: false)
                window.contentView = host
                window.appearance = NSAppearance(named: dark ? .darkAqua : .aqua)
                window.backgroundColor = .windowBackgroundColor
                host.frame = NSRect(origin: .zero, size: size)
                for _ in 0..<6 { host.layoutSubtreeIfNeeded() }

                for scroll in descendants(of: NSScrollView.self, in: host) {
                    let doc = scroll.documentView?.bounds.width ?? 0
                    XCTAssertLessThanOrEqual(doc, scroll.contentSize.width + 1,
                                             "\(name): content scrolls horizontally")
                }
                // The Usage pane hosts the menu-bar analytics view verbatim, which
                // keeps the popover's own controls (a segmented chart-metric
                // picker among them). The no-segmented-control rule is for the
                // native settings panes.
                if pane != .category(.usage) {
                    XCTAssertTrue(descendants(of: NSSegmentedControl.self, in: host).isEmpty,
                                  "\(name): settings must not use a segmented control")
                }

                if let captureDir {
                    let bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                    host.cacheDisplay(in: host.bounds, to: bitmap)
                    let dir = URL(fileURLWithPath: captureDir, isDirectory: true)
                    try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                    try bitmap.representation(using: .png, properties: [:])?
                        .write(to: dir.appendingPathComponent("\(name).png"))
                }
            }
        }
    }

    func testFullSettingsWindowSidebarRenders() async throws {
        try await checkSidebar("settings-window", size: NSSize(width: 980, height: 640), fullWindow: true) { _, dark in
            SettingsView()
                .environmentObject(makeEnvironment(claudeConnected: true))
                .environmentObject(makeConnectedClaude())
                .environment(\.colorScheme, dark ? .dark : .light)
        }
    }

    func testSidebarChipListRenders() async throws {
        try await checkSidebar("settings-sidebar", size: NSSize(width: 260, height: 520),
                         background: .windowBackgroundColor) { size, dark in
            List(SettingsCategory.allCases, id: \.self) { category in
                Label {
                    Text(category.title)
                } icon: {
                    SidebarIcon(systemName: category.systemImage, tint: category.chipTint)
                }
                .padding(.vertical, 3)
            }
            .listStyle(.sidebar)
            .frame(width: size.width, height: size.height)
            .environment(\.colorScheme, dark ? .dark : .light)
        }
    }

    private func checkSidebar<Content: View>(_ name: String, size: NSSize, fullWindow: Bool = false,
                                             background: NSColor? = nil,
                                             content: (NSSize, Bool) -> Content) async throws {
        _ = NSApplication.shared
        var lightPixels: [NSColor] = []
        var lightRows: [NSColor] = []
        var lightRowFrames: [CGRect] = []
        var lightBackingSize: CGSize = .zero
        for dark in [false, true] {
            let frame = NSRect(origin: .zero, size: size)
            let style: NSWindow.StyleMask = fullWindow
                ? [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView] : [.titled]
            let window = NSWindow(contentRect: frame, styleMask: style, backing: .buffered, defer: false)
            let appearance = try XCTUnwrap(NSAppearance(named: dark ? .darkAqua : .aqua))
            defer { if fullWindow { window.orderOut(nil) } }
            window.appearance = appearance
            let host: NSView
            var rows: [CGRect] = []
            if fullWindow {
                // The viewport includes the toolbar. A fixed SwiftUI content height
                // would add the title bar safe area again when the split view mounts.
                window.titlebarAppearsTransparent = true
                window.toolbarStyle = .unified
                window.toolbar = NSToolbar(identifier: "CodeRim.Settings.LayoutTest")
                let container = NSViewController()
                container.view = NSView(frame: frame)
                window.contentViewController = container
                let controller = NSHostingController(rootView: content(size, dark))
                controller.sizingOptions = []
                container.addChild(controller)
                host = container.view
                let split = controller.view
                split.translatesAutoresizingMaskIntoConstraints = false
                host.addSubview(split)
                NSLayoutConstraint.activate([
                    split.leadingAnchor.constraint(equalTo: host.leadingAnchor),
                    split.trailingAnchor.constraint(equalTo: host.trailingAnchor),
                    split.topAnchor.constraint(equalTo: host.topAnchor),
                    split.bottomAnchor.constraint(equalTo: host.bottomAnchor),
                ])
                window.setFrame(frame, display: false)
                window.center()
                // Let AppKit draw the sidebar material without activating the app
                // or making this window key. The chip-only test stays offscreen.
                window.orderBack(nil)
                for _ in 0..<4 {
                    try await Task.sleep(for: .milliseconds(25))
                    window.layoutIfNeeded()
                    host.layoutSubtreeIfNeeded()
                }
                let sidebar = try XCTUnwrap(descendants(of: NSOutlineView.self, in: host).first, name)
                XCTAssertEqual(sidebar.numberOfRows, SettingsCategory.allCases.count, name)
                for row in 0..<sidebar.numberOfRows {
                    let rect = sidebar.convert(sidebar.rect(ofRow: row), to: nil)
                    rows.append(rect)
                    XCTAssertTrue(window.contentLayoutRect.contains(rect), "\(name) clipped row \(row) at \(rect)")
                }
                window.displayIfNeeded()
            } else {
                let list = NSHostingView(rootView: content(size, dark))
                list.sizingOptions = []
                window.contentView = list
                if let background { window.backgroundColor = background }
                list.frame = frame
                host = list
            }
            for _ in 0..<8 { host.layoutSubtreeIfNeeded() }
            XCTAssertEqual(host.bounds.size, size, name)
            XCTAssertEqual(host.effectiveAppearance.bestMatch(from: [.aqua, .darkAqua]), appearance.name, name)
            let bitmap: NSBitmapImageRep
            if fullWindow, #available(macOS 14.4, *) {
                let number = window.windowNumber
                let windowID = try XCTUnwrap(number > 0 ? CGWindowID(exactly: number) : nil, name)
                let image = try await Self.composite(windowID, size: size)
                bitmap = NSBitmapImageRep(cgImage: image)
            } else {
                bitmap = try XCTUnwrap(host.bitmapImageRepForCachingDisplay(in: host.bounds))
                appearance.performAsCurrentDrawingAppearance {
                    host.cacheDisplay(in: host.bounds, to: bitmap)
                }
            }
            let backingSize = host.convertToBacking(NSRect(origin: .zero, size: size)).size
            let rightToLeft = host.userInterfaceLayoutDirection == .rightToLeft
            XCTAssertEqual(bitmap.pixelsWide, Int(backingSize.width), name)
            XCTAssertEqual(bitmap.pixelsHigh, Int(backingSize.height), name)

            // The split view reserves at least 200 points for navigation. Changes
            // in the detail pane must not hide a blank or unchanged sidebar.
            let width = min(bitmap.pixelsWide, Int(200 * backingSize.width / size.width))
            let start = rightToLeft ? bitmap.pixelsWide - width : 0
            var pixels: [NSColor] = []
            var rowPixels: [NSColor] = []
            var covered = Set<Int>()
            for y in stride(from: 0, to: bitmap.pixelsHigh, by: 8) {
                for x in stride(from: start, to: start + width, by: 8) {
                    let color = try XCTUnwrap(bitmap.colorAt(x: x, y: y))
                    pixels.append(color)
                    if fullWindow {
                        // Bitmap rows start at the top. AppKit window coordinates start at the bottom.
                        let point = CGPoint(x: (CGFloat(x) + 0.5) * size.width / backingSize.width,
                                            y: size.height - (CGFloat(y) + 0.5) * size.height / backingSize.height)
                        if let row = rows.firstIndex(where: { $0.contains(point) }) {
                            covered.insert(row)
                            rowPixels.append(color)
                        }
                    }
                }
            }
            XCTAssertGreaterThanOrEqual(Set(pixels).count, SettingsCategory.allCases.count,
                                        "\(name) lacks the sidebar's range of colors")
            if fullWindow {
                // Toolbar or title-bar changes alone must not satisfy the appearance check.
                XCTAssertEqual(covered.count, SettingsCategory.allCases.count, name)
                XCTAssertGreaterThanOrEqual(Set(rowPixels).count, SettingsCategory.allCases.count, name)
                if dark {
                    XCTAssertEqual(rows, lightRowFrames, name)
                    XCTAssertEqual(backingSize, lightBackingSize, name)
                    XCTAssertEqual(rowPixels.count, lightRows.count, name)
                    XCTAssertFalse(rowPixels == lightRows, "\(name) sidebar row samples did not change")
                } else {
                    lightRowFrames = rows
                    lightBackingSize = backingSize
                    lightRows = rowPixels
                }
            }
            if dark {
                XCTAssertFalse(pixels == lightPixels, "\(name) rendered the same samples in both appearances")
            } else {
                lightPixels = pixels
            }
            let png = try XCTUnwrap(bitmap.representation(using: .png, properties: [:]))
            if let captureDir = ProcessInfo.processInfo.environment["CODERIM_LAYOUT_CAPTURE_DIR"] {
                let dir = URL(fileURLWithPath: captureDir, isDirectory: true)
                try FileManager.default.createDirectory(at: dir, withIntermediateDirectories: true)
                try png.write(to: dir.appendingPathComponent("\(name)-\(dark ? "dark" : "light").png"))
            }
        }
    }

    // A view cache omits the background AppKit composites behind a vibrant
    // sidebar. Capture just this process's test window, including that material.
    @available(macOS 14.4, *)
    private nonisolated static func composite(_ id: CGWindowID, size: CGSize) async throws -> CGImage {
        let content = try await SCShareableContent.currentProcess
        let target = try XCTUnwrap(content.windows.first {
            $0.windowID == id && $0.frame.size == size
                && $0.owningApplication?.processID == ProcessInfo.processInfo.processIdentifier
        }, "Settings test window unavailable")
        let filter = SCContentFilter(desktopIndependentWindow: target)
        let configuration = SCStreamConfiguration()
        configuration.showsCursor = false
        configuration.ignoreShadowsSingleWindow = true
        configuration.includeChildWindows = false
        let scale = CGFloat(filter.pointPixelScale)
        configuration.width = Int(target.frame.width * scale)
        configuration.height = Int(target.frame.height * scale)
        return try await SCScreenshotManager.captureImage(contentFilter: filter, configuration: configuration)
    }

    // MARK: fixtures

    private func makeEnvironment(claudeConnected: Bool) -> SettingsEnvironment {
        SettingsEnvironment(
            codexStore: isolatedLayoutUsageStore(automaticallyRefresh: false),
            claudeStore: isolatedLayoutUsageStore(provider: .claude, automaticallyRefresh: false),
            limitStore: AccountLimitStore(provider: SettingsLayoutTestLimitProvider(), pollingInterval: nil),
            claude: makeConnectedClaude(),
            codexAccounts: AccountLayoutFixture.emptyStore()
        )
    }

    private func makeConnectedClaude() -> ClaudeIntegrationStore {
        ClaudeIntegrationStore(automaticallyRefresh: false)
    }

    private func descendants<T: NSView>(of type: T.Type, in view: NSView) -> [T] {
        ((view as? T).map { [$0] } ?? []) + view.subviews.flatMap { descendants(of: type, in: $0) }
    }
}

/// Renders one pane's detail body directly (no `NavigationSplitView`) so a
/// single window shows exactly the pane under test.
private struct SettingsPaneHarness: View {
    let pane: SettingsPane
    var body: some View {
        switch pane {
        case .category(.general): GeneralSettingsView()
        case .category(.usage): UsageSettingsView()
        case .category(.providers): ProvidersSettingsView()
        case .category(.notch): NotchSettingsView()
        case .category(.advanced): AdvancedSettingsView()
        case .category(.about): AboutSettingsView()
        case .provider(let provider): ProviderSettingsView(provider: provider)
        case .notchProvider(let id): NotchProviderSettingsView(providerID: id)
        }
    }
}

private struct SettingsLayoutTestLimitProvider: AccountLimitProviding {
    func readLimits() async throws -> AccountLimitsSnapshot {
        throw AccountLimitError.trustedAppServerNotFound
    }
}
