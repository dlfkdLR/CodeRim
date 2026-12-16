import SwiftUI

@MainActor
private final class AboutApplicationIcon: ObservableObject {
    static let shared = AboutApplicationIcon()
    @Published private(set) var image: NSImage?
    @Published private(set) var bundledImage: NSImage?
    private var isLoading = false

    private nonisolated static let size = NSSize(width: 128, height: 128)

    private nonisolated static func snapshot(of icon: NSImage) -> CGImage? {
        let canvas = NSImage(size: size, flipped: false) { rect in
            icon.draw(in: rect, from: .zero, operation: .sourceOver, fraction: 1)
            return true
        }
        return canvas.cgImage(forProposedRect: nil, context: nil, hints: nil)
    }

    func loadIfNeeded() {
        guard image == nil, !isLoading else { return }
        isLoading = true
        // A named lookup can leave IconServices work for NSApp.applicationIconImage.
        // Render the system icon (including Finder overrides) at AppKit's 128 pt
        // canvas size here, so opening any settings pane won't block on that work.
        DispatchQueue.global(qos: .userInitiated).async {
            // IconServices may stall. Supply the bundled artwork on the same
            // queue first, preserving the Finder override when it becomes available.
            if let name = Bundle.main.object(forInfoDictionaryKey: "CFBundleIconFile") as? String,
               let url = Bundle.main.url(forResource: name, withExtension: "icns"),
               let bundled = NSImage(contentsOf: url), let preview = Self.snapshot(of: bundled) {
                DispatchQueue.main.async {
                    self.bundledImage = NSImage(cgImage: preview, size: Self.size)
                }
            }
            let icon = NSWorkspace.shared.icon(forFile: Bundle.main.bundlePath)
            let snapshot = Self.snapshot(of: icon)
            DispatchQueue.main.async {
                if let snapshot {
                    self.image = NSImage(cgImage: snapshot, size: Self.size)
                    self.bundledImage = nil
                }
                self.isLoading = false
            }
        }
    }
}

struct AboutSettingsView: View {
    @ObservedObject private var applicationIcon = AboutApplicationIcon.shared

    static func prepareApplicationIcon() {
        AboutApplicationIcon.shared.loadIfNeeded()
    }

    private var version: String {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "Development"
    }

    private var build: String? {
        Bundle.main.object(forInfoDictionaryKey: "CFBundleVersion") as? String
    }

    var body: some View {
        SettingsForm {
            appHeader
                .onAppear { applicationIcon.loadIfNeeded() }

            SettingsSection(title: "Application") {
                SettingsValueRow(title: "Version", value: version)
                if let build {
                    SettingsValueRow(title: "Build", value: build)
                }
            }

            SettingsSection(title: "Updates") {
                SettingsButtonRow(title: "Check for Updates…", systemImage: "arrow.triangle.2.circlepath",
                                  isEnabled: UpdateService.shared.isAvailable) {
                    UpdateService.shared.checkForUpdates()
                }
            }
            SettingsNote("Uses the signed CodeRim update feed. Token usage data is never sent.")

            SettingsSection(title: "Project") {
                SettingsLinkRow(title: "Open Source on GitHub", systemImage: "chevron.left.forwardslash.chevron.right",
                                destination: URL(string: "https://github.com/dlfkdLR/CodeRim")!)
                SettingsLinkRow(title: "View Releases", systemImage: "shippingbox",
                                destination: URL(string: "https://github.com/dlfkdLR/CodeRim/releases")!)
                SettingsLinkRow(title: "Read MIT License", systemImage: "doc.text",
                                destination: bundledNotice("LICENSE"))
            }

            SettingsNote("Includes code and design adapted from Codenotch. Copyright © 2026 Vinz, MIT License.")

            SettingsNote("CodeRim is an independent utility and is not affiliated with or endorsed by OpenAI or Anthropic.")
        }
    }

    private func bundledNotice(_ name: String) -> URL {
        Bundle.main.url(forResource: name, withExtension: "txt")
            ?? URL(string: "https://github.com/dlfkdLR/CodeRim/blob/main/\(name)")!
    }

    private var appHeader: some View {
        VStack(spacing: 8) {
            Group {
                if let icon = applicationIcon.image ?? applicationIcon.bundledImage {
                    Image(nsImage: icon).resizable()
                } else {
                    Image(nsImage: CodeRimMark.image(size: 64)).resizable()
                }
            }
            .scaledToFit()
            .frame(width: 64, height: 64)
            .accessibilityHidden(true)

            Text("CodeRim")
                .font(.title2.weight(.semibold))
            Text("Version \(version)")
                .font(.callout)
                .foregroundStyle(.secondary)
        }
        .frame(maxWidth: .infinity)
        .padding(.top, 6)
        .padding(.bottom, 4)
        .accessibilityElement(children: .combine)
    }
}
