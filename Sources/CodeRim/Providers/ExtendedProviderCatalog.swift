import AppKit
import Foundation
import CodexBarCore

/// Provider identities follow the pinned upstream registry. Existing archive keys never change meaning.
enum ExtendedProviderCatalog {
    static let revision = "51ed16bdd3abe35ec53af99818e1b5f0d2a631d3"
    static let nativeIDs: Set<String> = ["codex", "claude", "copilot", "cursor", "grok",
        "opencode", "commandcode", "glm", "ollama", "gemini"]

    static func localID(_ provider: CodexBarCore.UsageProvider) -> String {
        switch provider {
        case .antigravity: "gemini"
        case .gemini: "gemini-cli"
        case .zai: "glm"
        case .opencodego: "opencode"
        case .opencode: "opencode-zen"
        default: provider.rawValue
        }
    }

    static let all: [ProviderDescriptor] = {
        // The pinned core offers only this process-local namespace for legacy session files.
        // Keep those caches out of another application's Application Support directory.
        setenv("CODEXBAR_TEST_SESSION_FILE_ISOLATION", "1", 1)
        if CodexBarCoreResourceSmoke.isRequested() { exit(CodexBarCoreResourceSmoke.run()) }
        return ProviderDescriptorRegistry.all
    }()

    // Share the snapshot with the provider and settings lists.
    private static let additionalIndices = all.indices.filter { !nativeIDs.contains(localID(all[$0].id)) }
    static var additions: some RandomAccessCollection<ProviderDescriptor> {
        additionalIndices.lazy.map { all[$0] }
    }

    // Index the pinned snapshot by CodeRim's archive keys, preserving the first match.
    private static let indexByLocalID = Dictionary(
        all.indices.lazy.map { (localID(all[$0].id), $0) },
        uniquingKeysWith: { first, _ in first }
    )

    static func descriptor(for localID: String) -> ProviderDescriptor? {
        indexByLocalID[localID].map { all[$0] }
    }

    static func isExtended(_ localID: String) -> Bool {
        !nativeIDs.contains(localID) && indexByLocalID[localID] != nil
    }

    static func guide(for localID: String) -> ExtendedProviderGuide? {
        guard let index = indexByLocalID[localID] else { return nil }
        return ExtendedProviderGuides.all[all[index].id.rawValue]
    }

    @MainActor static func makeProviders() -> [any NotchProvider] {
        #if CODERIM_RUST_ACCOUNTING
        additions.map { ExtendedNotchProvider(descriptor: $0, ownedOnly: true) }
        #else
        additions.map { ExtendedNotchProvider(descriptor: $0) }
        #endif
    }
}

extension ExtendedProviderCatalog {
    static func apiKeySettingsRoute(displayName: String, summary: String) -> SignInRoute {
        .guided(.init(name: displayName, action: .settings,
            note: "Paste your \(displayName) API key in its settings. " + summary))
    }

    /// How adding this provider gets the user signed in, from what the provider reads:
    /// a website session opens its login page, an API key opens its settings, and a
    /// tool with a login command runs it. Anything else keeps its written guidance.
    static func signInRoute(for descriptor: ProviderDescriptor, displayName: String) -> SignInRoute {
        if descriptor.id == .gemini { return geminiSignInRoute(displayName: displayName) }
        if descriptor.id == .kiro {
            return .guided(.init(name: displayName, action: .terminal(command: "kiro-cli login"),
                note: "A Terminal window runs `kiro-cli login`. Finish it in your browser and CodeRim connects on its own.",
                installURL: URL(string: "https://kiro.dev/cli/")))
        }
        if descriptor.id == .jetbrains {
            let ides = ["com.jetbrains.intellij", "com.jetbrains.intellij.ce", "com.jetbrains.pycharm", "com.jetbrains.WebStorm",
                        "com.jetbrains.goland", "com.jetbrains.CLion", "com.jetbrains.rider", "com.jetbrains.PhpStorm", "com.google.android.studio"]
            if let ide = ides.first(where: { NSWorkspace.shared.urlForApplication(withBundleIdentifier: $0) != nil }),
               let url = NSWorkspace.shared.urlForApplication(withBundleIdentifier: ide) {
                return .openApp(bundleID: ide, name: url.deletingPathExtension().lastPathComponent)
            }
            return .guidance("Install a JetBrains IDE, sign in to JetBrains AI there and use it once. CodeRim reads the IDE's own quota file.")
        }
        let modes = descriptor.fetchPlan.sourceModes
        let summary = guide(for: localID(descriptor.id))?.summary ?? ""
        let page = [descriptor.metadata.dashboardURL, descriptor.metadata.subscriptionDashboardURL]
            .compactMap { $0 }.compactMap(URL.init(string:)).first { $0.scheme == "https" }
        if let page, modes.contains(.web) || descriptor.metadata.browserCookieOrder != nil {
            return .guided(.init(name: displayName, action: .browser(page),
                note: "Sign in on the \(displayName) website in your browser. CodeRim then reads that browser session — if macOS asks to let CodeRim use your browser's saved data, choose Always Allow.",
                importsBrowserSession: true))
        }
        if modes.contains(.api), !modes.contains(.web), !modes.contains(.oauth), !modes.contains(.cli) {
            return apiKeySettingsRoute(displayName: displayName, summary: summary)
        }
        if modes.contains(.api), let page {
            return .guided(.init(name: displayName, action: .browser(page),
                note: "Sign in to \(displayName), create an API key, and paste it in the provider's settings."))
        }
        return .guidance("Configure \(displayName) in its provider settings. " + summary)
    }
}

extension ExtendedProviderCatalog {
    /// Gemini reads the Google sign-in the Gemini CLI keeps, so there is no key to paste:
    /// the CLI's first run offers "Login with Google" and writes that sign-in itself.
    static func geminiSignInRoute(displayName: String, home: URL = FileManager.default.homeDirectoryForCurrentUser,
                                  searchPath: [String] = (ProcessInfo.processInfo.environment["PATH"] ?? "").split(separator: ":").map(String.init)) -> SignInRoute {
        let candidates = searchPath + ["/usr/local/bin", "/opt/homebrew/bin", home.appendingPathComponent(".npm-global/bin").path,
                                        home.appendingPathComponent(".local/bin").path]
        let cli = candidates.map { $0 + "/gemini" }.first { FileManager.default.isExecutableFile(atPath: $0) }
        if let cli {
            // A CLI set to an API key never offers Google sign-in by itself, and CodeRim cannot read
            // usage from a key: say so up front instead of leaving the sign-in waiting forever.
            if usesKeyAuthentication(home: home) {
                return .guided(.init(name: displayName, action: .terminal(command: cli),
                    note: "Your Gemini CLI is set to an API key, which CodeRim cannot read usage from. In Terminal: type /auth, choose Sign in with Google, finish in your browser, then type /quit. Personal Google accounts can no longer sign in through the Gemini CLI; if Google refuses, add Antigravity instead.",
                    hint: "Gemini is set to an API key, but CodeRim reads the Google sign-in.\n1. Type /auth and press Enter.\n2. Choose Sign in with Google and finish in your browser.\n3. When it says Authentication succeeded, type /quit.\nIf Google says this client is no longer supported for individuals, personal accounts moved to Antigravity: close this window and add Antigravity in CodeRim instead."))
            }
            return .guided(.init(name: displayName, action: .terminal(command: cli),
                note: "Personal Google accounts (including AI Pro and Ultra) can no longer sign in to Gemini CLI — choose Use Antigravity instead. For a Workspace or education account, a Terminal window opens Gemini: choose Sign in with Google, then type /quit.",
                hint: "1. Choose Sign in with Google and finish in your browser.\n2. When it says Authentication succeeded, type /quit.\nIf Google says this client is no longer supported for individuals, personal accounts moved to Antigravity: close this window and add Antigravity in CodeRim instead."))
        }
        return .guided(.init(name: displayName,
            action: .browser(URL(string: "https://github.com/google-gemini/gemini-cli#quickstart")!),
            note: "Install the Gemini CLI from this page, then choose Sign in again: it signs in with your Google account."))
    }
}

extension ExtendedProviderCatalog {
    static func usesKeyAuthentication(home: URL) -> Bool {
        let path = home.appendingPathComponent(".gemini/settings.json")
        guard let data = try? Data(contentsOf: path),
              let json = try? JSONSerialization.jsonObject(with: data) as? [String: Any],
              let type = ((json["security"] as? [String: Any])?["auth"] as? [String: Any])?["selectedType"] as? String
        else { return false }
        return type != "oauth-personal"
    }
}

struct ExtendedProviderGuide: Sendable {
    let document: String
    let summary: String
    let environmentKeys: [String]
    var url: URL {
        URL(string: "https://github.com/steipete/CodexBar/blob/\(ExtendedProviderCatalog.revision)/docs/\(document)")!
    }
}
