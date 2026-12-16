import SwiftUI

@MainActor
private final class AboutApplicationIcon: ObservableObject {
    static let shared = AboutApplicationIcon()
    @Published private(set) var image: NSImage?

    private var isLoading = false

    func loadIfNeeded() {
        guard image == nil, !isLoading else { return }
        isLoading = true
        // A named lookup can leave IconServices work for NSApp.applicationIconImage.
        // Render the system icon (including Finder overrides) at AppKit's 128 pt
        // canvas size here, so opening any settings pane won't block on that work.
        DispatchQueue.global(qos: .userInitiated).async {
            let size = NSSize(width: 128, height: 128)
            let icon = NSWorkspace.shared.icon(forFile: Bundle.main.bundlePath)
            let canvas = NSImage(size: size, flipped: false) { rect in
                icon.draw(in: rect, from: .zero, operation: .sourceOver, fraction: 1)
                return true
            }
            let snapshot = canvas.cgImage(forProposedRect: nil, context: nil, hints: nil)
            DispatchQueue.main.async {
                if let snapshot {
                    self.image = NSImage(cgImage: snapshot, size: size)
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
                if let icon = applicationIcon.image {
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
