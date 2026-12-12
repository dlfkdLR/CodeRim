import Foundation

/// Reads Ollama Cloud usage using the environment key or the key saved in Settings.
/// Local model monitoring belongs to the separate Ollama Local provider.
///
/// Ported from the MIT-licensed Codenotch (`OllamaProvider`).
@MainActor
final class OllamaNotchProvider: NotchProvider {
    let id = "ollama"
    let displayName = "Ollama"
    #if CODERIM_RUST_ACCOUNTING
    var requiresVerifiedArchiveOwner: Bool { true }
    func accountIdentity() -> String? { key().map { AccountIdentity.fingerprint(id, $0) } }
    #endif
    let glyph: ProviderGlyph = .ollama
    var isVisibleWhenAbsent: Bool { false }

    private let endpoint = URL(string: "https://ollama.com/api/usage")!
    private let injectedSession: URLSession?
    private let key: @Sendable () -> String?

    init(session: URLSession? = nil,
         key: (@Sendable () -> String?)? = nil) {
        self.injectedSession = session
        self.key = key ?? { OllamaCredentials.load() }
    }

    var signInRoute: SignInRoute {
        #if CODERIM_RUST_ACCOUNTING
        .guided(.init(name: "Ollama", action: .settings, note: "Save an Ollama API key in Settings ▸ Notch."))
        #else
        .guided(.init(name: "Ollama", action: .browser(URL(string: "https://ollama.com/settings/keys")!),
            note: "Create a key on ollama.com, then export OLLAMA_API_KEY in your shell. CodeRim detects it."))
        #endif
    }

    func account() -> ProviderAccount? {
        guard key() != nil else { return nil }
        return ProviderAccount(label: nil, plan: nil, source: "Ollama",
                               manageURL: URL(string: "https://ollama.com/settings"))
    }

    func fetchSnapshot() async throws -> ProviderSnapshot {
        guard let key = key() else { throw NotchProviderError.needsAuth }

        var request = URLRequest(url: endpoint)
        request.setValue("Bearer \(key)", forHTTPHeaderField: "Authorization")
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.timeoutInterval = 15

        let (data, response) = try await BoundedHTTP.data(for: request, on: injectedSession ?? ProviderSession.shared)
        let status = (response as? HTTPURLResponse)?.statusCode ?? 0
        if status == 401 || status == 403 { throw NotchProviderError.needsAuth }
        guard (200..<300).contains(status) else {
            throw NotchProviderError.badResponse(status: status)
        }

        // Size only — see the note in `CursorNotchProvider`. An account's usage
        // response is not something to write into the system log.
        NotchLog.usage.debug("ollama usage -> \(data.count, privacy: .public) bytes")

        #if CODERIM_RUST_ACCOUNTING
        let result = try OllamaUsage.parse(data)
        #else
        let result = try OllamaUsage.parse(String(data: data, encoding: .utf8) ?? "")
        #endif
        return ProviderSnapshot(
            id: id, displayName: displayName, glyph: glyph,
            fidelity: .official, status: .ok,
            windows: result.windows, headlineID: result.headlineID
        )
    }
}

/// The Ollama Cloud API key: `OLLAMA_API_KEY` from the environment first, then a
/// key the user pasted into Settings ▸ Notch (kept in the login Keychain under a
/// service no other app uses).
enum OllamaCredentials {
    static let keychainService = "dev.codexmeter.ollama-api-key"
    static let keychainAccount = "codexmeter"

    static func load(environment: [String: String] = ProcessInfo.processInfo.environment,
                     service: String = keychainService) -> String? {
        OllamaKeyPolicy.resolve(environmentKey: environment["OLLAMA_API_KEY"]) {
            NotchKeychain.read(service: service, account: keychainAccount)
        }
    }

    static var isPresent: Bool { load() != nil }

    /// Whether a key came from the user's own paste (vs. the environment) —
    /// the Settings row only offers to clear what it can clear.
    static var hasStoredKey: Bool {
        NotchKeychain.read(service: keychainService, account: keychainAccount) != nil
    }

    @discardableResult
    static func store(_ key: String, service: String = keychainService) -> Bool {
        edit(.assign, draft: key, service: service).succeeded
    }

    static func edit(_ intent: OllamaKeyPolicy.Intent, draft: String, service: String = keychainService)
        -> (succeeded: Bool, display: OllamaKeyPolicy.Display) {
        OllamaKeyPolicy.edit(intent, draft: draft, write: {
            NotchKeychain.store($0, service: service, account: keychainAccount)
        }, remove: { delete(service: service) })
    }

    @discardableResult
    static func delete(service: String = keychainService) -> Bool {
        NotchKeychain.delete(service: service, account: keychainAccount)
    }
}
