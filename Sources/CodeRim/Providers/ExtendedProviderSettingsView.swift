import SwiftUI
import CodexBarCore

struct ExtendedProviderSettingsView: View {
    let descriptor: ProviderDescriptor
    /// A connected provider keeps its settings tucked away; one that is not connected shows only
    /// what it takes to connect: the key or session it reads, and one Connect button.
    var isConnected = false
    @State private var configuration: ExtendedProviderConfiguration
    @State private var message: String?
    @State private var loaded = false
    #if CODERIM_RUST_ACCOUNTING
    @State private var loadedMoonshotKey: String?
    #endif

    init(descriptor: ProviderDescriptor, isConnected: Bool = false) {
        self.descriptor = descriptor
        self.isConnected = isConnected
        _configuration = State(initialValue: .init(providerID: descriptor.id))
    }

    private var guide: ExtendedProviderGuide? { ExtendedProviderGuides.all[descriptor.id.rawValue] }
    private var localID: String { ExtendedProviderCatalog.localID(descriptor.id) }
    #if CODERIM_RUST_ACCOUNTING
    private var usesNamedAPISettings: Bool {
        switch descriptor.id {
        case .openrouter, .clawrouter, .codebuff, .crof, .moonshot, .deepgram, .sub2api, .openai, .azureopenai, .litellm, .llmproxy, .xai: true
        default: false
        }
    }

    private var storedPluginKeyNames: [String] {
        guard let primary = MigrationProviderAccess.api[descriptor.id.rawValue]?.key else { return [] }
        if descriptor.id == .crof { return CrofSettingsReader.apiKeyEnvironmentKeys }
        if descriptor.id == .moonshot { return MoonshotSettingsReader.apiKeyEnvironmentKeys }
        return descriptor.id == .openrouter ? [primary, OpenRouterSettingsReader.managementAPIKeyEnvironmentKey] : [primary]
    }
    #endif

    private var hasCookies: Bool {
        #if CODERIM_RUST_ACCOUNTING
        if usesNamedAPISettings { return false }
        #endif
        return descriptor.id != .stepfun && (descriptor.metadata.browserCookieOrder != nil || descriptor.fetchPlan.sourceModes.contains(.web))
    }

    /// Anything the user can type or paste to connect this provider.
    private var hasCredentialInputs: Bool {
        descriptor.credentials?.supportsAPIKeyOverride == true || descriptor.credentials?.usesSecretKey == true
            || descriptor.id == .stepfun || hasCookies || descriptor.credentials?.usesRegion == true
            || descriptor.config.workspaceIDValidationOrder != nil || descriptor.id == .azureopenai || descriptor.id == .openai
            || descriptor.config.supportsEnterpriseHost
    }

    var body: some View {
        #if CODERIM_RUST_ACCOUNTING
        Group {
            if usesNamedAPISettings {
                legacySettings
            } else if MigrationProviderAccess.api[descriptor.id.rawValue] != nil || [.copilot, .wayfinder, .alibabatokenplan].contains(descriptor.id) {
                SettingsSection(title: "Connection settings") {
                    VStack(alignment: .leading, spacing: 12) {
                        if descriptor.id == .bedrock {
                            SecureField("AWS access key ID", text: field(\.apiKey))
                                .accessibilityIdentifier("provider.\(localID).apiKey")
                        } else if descriptor.id != .wayfinder && descriptor.id != .alibabatokenplan {
                            SecureField(apiKeyLabel, text: Binding(
                                get: { MigrationProviderAccess.savedAPIKey(configuration, for: descriptor.id) ?? "" },
                                set: { MigrationProviderAccess.setAPIKey($0, in: &configuration, for: descriptor.id) }))
                                .accessibilityIdentifier("provider.\(localID).apiKey")
                        }
                        if descriptor.id == .bedrock {
                            SecureField("AWS secret access key", text: field(\.secretKey))
                            if configuration.provider.pluginSecrets?[BedrockSettingsReader.accessKeyIDKey] != nil {
                                SecureField("Saved provider access key ID", text: pluginSecretBinding(BedrockSettingsReader.accessKeyIDKey))
                            }
                            ForEach([BedrockSettingsReader.accessKeyIDKey, BedrockSettingsReader.secretAccessKeyKey], id: \.self) { key in
                                if configuration.environment[key] != nil {
                                    SecureField(key, text: environmentBinding(key))
                                }
                            }
                            SecureField("AWS session token (optional)", text: environmentBinding("AWS_SESSION_TOKEN"))
                        }
                        if descriptor.id == .kimi {
                            TextField("Endpoint / base URL", text: field(\.enterpriseHost))
                        }
                        if descriptor.id == .doubao {
                            SecureField("Volcengine secret access key (for a signed key pair)", text: field(\.secretKey))
                        }
                        if descriptor.id == .openai {
                            SecureField("OpenAI API key (optional)", text: environmentBinding("OPENAI_API_KEY"))
                        }
                        if let notice = ExtendedProviderConfiguration.billableNotice(for: descriptor.id) {
                            Toggle("Allow potentially billed monitoring requests", isOn: $configuration.allowBillableRequests)
                            Text(notice).font(.caption).foregroundStyle(.secondary)
                        }
                        if descriptor.credentials?.usesRegion == true {
                            TextField("Region", text: field(\.region))
                        }
                        ForEach((MigrationProviderAccess.options[descriptor.id.rawValue] ?? []).sorted(), id: \.self) { key in
                            TextField(key, text: environmentBinding(key))
                        }
                        Button(isConnected ? "Save and refresh" : "Connect") { save() }
                            .disabled(!loaded)
                            .accessibilityIdentifier("provider.\(localID).save")
                        if let message { Text(message).font(.caption) }
                    }
                    .padding(.horizontal, SettingsMetrics.rowInset).padding(.vertical, 12)
                }
                .task(id: localID) { loadConfiguration() }
            }
        }
        #else
        legacySettings
        #endif
    }

    #if CODERIM_RUST_ACCOUNTING
    private func pluginSecretBinding(_ key: String) -> Binding<String> {
        Binding(get: { configuration.provider.pluginSecrets?[key] ?? "" },
                set: { configuration.provider.pluginSecrets?[key] = configuration.environmentInput($0, for: key) })
    }

    private func environmentBinding(_ key: String) -> Binding<String> {
        Binding(get: { configuration.environment[key] ?? "" },
                set: { configuration.environment[key] = configuration.environmentInput($0, for: key) })
    }

    #endif

    private func loadConfiguration() {
        do {
            configuration = try ExtendedProviderConfigurationStore.load(descriptor, interactive: true)
            #if CODERIM_RUST_ACCOUNTING
            loadedMoonshotKey = descriptor.id == .moonshot ? configuration.provider.apiKey : nil
            #endif
            loaded = true
        } catch { message = error.localizedDescription; loaded = false }
    }

    private var legacySettings: some View {
        Group {
            if isConnected {
                SettingsSection(title: "Connection settings") {
                    DisclosureGroup("Show settings") { form.padding(.top, 8) }
                        .padding(.horizontal, SettingsMetrics.rowInset).padding(.vertical, 10)
                }
            } else if hasCredentialInputs {
                SettingsSection(title: "Connect") {
                    form.padding(.horizontal, SettingsMetrics.rowInset).padding(.vertical, 12)
                }
            }
        }
        .task(id: localID) { loadConfiguration() }
    }

    private var form: some View {
        VStack(alignment: .leading, spacing: 12) {
                if isConnected, let guide {
                    Text(guide.summary).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                }
                if isConnected || descriptor.fetchPlan.sourceModes.count > 2 {
                    Picker("Source", selection: sourceBinding) {
                        ForEach(ProviderSourceMode.allCases.filter { descriptor.fetchPlan.sourceModes.contains($0) }, id: \.rawValue) {
                            Text($0.rawValue.capitalized).tag($0)
                        }
                    }
                }
                if descriptor.credentials?.supportsAPIKeyOverride == true {
                    SecureField(apiKeyLabel, text: field(\.apiKey))
                        .accessibilityIdentifier("provider.\(localID).apiKey")
                }
                if descriptor.credentials?.usesSecretKey == true {
                    SecureField(descriptor.id == .stepfun ? "Password" : "Secret key", text: field(\.secretKey))
                }
                if descriptor.id == .stepfun {
                    Text("Use STEPFUN_USERNAME and STEPFUN_PASSWORD in Additional provider settings, or paste an Oasis-Token below.")
                        .font(.caption).foregroundStyle(.secondary)
                    SecureField("Oasis-Token (optional)", text: Binding(
                        get: { configuration.provider.cookieHeader ?? "" },
                        set: {
                            configuration.provider.cookieHeader = $0.isEmpty ? nil : $0
                            configuration.provider.cookieSource = $0.isEmpty ? .auto : .manual
                        }))
                }
                if hasCookies {
                    Toggle("Import this provider's browser session", isOn: Binding(
                        get: { configuration.provider.cookieSource == .auto },
                        set: { configuration.provider.cookieSource = $0 ? .auto : .manual }))
                    if configuration.provider.cookieSource != .auto {
                        SecureField("Session token or Cookie header", text: field(\.cookieHeader))
                    }
                }
                if descriptor.credentials?.usesRegion == true {
                    TextField(descriptor.id == .stepfun ? "Username" : "Region", text: field(\.region))
                }
                #if CODERIM_RUST_ACCOUNTING
                if configuration.hasUnboundMoonshotKey && configuration.moonshotKeyMatches(loadedMoonshotKey) {
                    Button("Connect saved key to " + configuration.moonshotRegion.displayName) {
                        save(confirmMoonshotRegion: true)
                    }
                    .disabled(!loaded)
                    .accessibilityIdentifier("provider.moonshot.confirmRegion")
                }
                #endif
                if descriptor.config.workspaceIDValidationOrder != nil || descriptor.id == .azureopenai || descriptor.id == .openai {
                    TextField(descriptor.id == .azureopenai ? "Deployment name" : "Workspace / project ID", text: field(\.workspaceID))
                }
                if descriptor.config.supportsEnterpriseHost {
                    TextField("Endpoint / base URL", text: field(\.enterpriseHost))
                }
                if let keys = guide?.environmentKeys, !keys.isEmpty {
                    DisclosureGroup("Additional provider settings") {
                        VStack(alignment: .leading, spacing: 10) {
                            #if CODERIM_RUST_ACCOUNTING
                            if usesNamedAPISettings {
                                // Some older profiles hold an independent key in the provider record.
                                // Keep both slots editable when they coexist.
                                ForEach(storedPluginKeyNames, id: \.self) { key in
                                    if configuration.provider.pluginSecrets?[key] != nil {
                                        let label = switch descriptor.id {
                                        case .crof, .moonshot: "Saved provider API key · " + key
                                        case .openrouter where key == OpenRouterSettingsReader.managementAPIKeyEnvironmentKey: "Saved provider management API key"
                                        default: "Saved provider API key"
                                        }
                                        SecureField(label, text: pluginSecretBinding(key))
                                            .accessibilityLabel(label)
                                    }
                                }
                            }
                            #endif
                            ForEach(keys, id: \.self) { key in
                                VStack(alignment: .leading, spacing: 4) {
                                    Text(key).font(.caption).textSelection(.enabled)
                                    SecureField("Optional value", text: Binding(
                                        get: { configuration.environment[key] ?? "" },
                                        set: { configuration.environment[key] = configuration.environmentInput($0, for: key) }))
                                        .accessibilityLabel(key)
                                }
                            }
                        }.padding(.top, 8)
                    }
                }
                if let notice = ExtendedProviderConfiguration.billableNotice(for: descriptor.id) {
                    Text(notice).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
                    Toggle("Allow potentially billed monitoring requests", isOn: $configuration.allowBillableRequests)
                }
                HStack {
                    Button(isConnected ? "Save and refresh" : "Connect") { save() }.disabled(!loaded)
                        .buttonStyle(SettingsPillButtonStyle(tint: isConnected ? nil : .accentColor))
                        .accessibilityIdentifier("provider.\(localID).save")
                    if let guide { Link("Instructions", destination: guide.url).font(.callout) }
                    if let destination = descriptor.metadata.dashboardURL.flatMap(URL.init(string:)) {
                        Link(!isConnected && descriptor.credentials?.supportsAPIKeyOverride == true ? "Get a key" : "Dashboard", destination: destination).font(.callout)
                    }
                }
                if let message { Text(message).font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true) }
                Text("Saved in this Mac's Keychain.")
                    .font(.caption).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            }
        .textFieldStyle(.roundedBorder)
    }

    private var apiKeyLabel: String { descriptor.credentials?.apiKeyDebugLabel ?? "API key or access token" }
    private var sourceBinding: Binding<ProviderSourceMode> {
        Binding(get: { configuration.provider.source ?? .auto }, set: { configuration.provider.source = $0 })
    }
    private func field(_ path: WritableKeyPath<ProviderConfig, String?>) -> Binding<String> {
        Binding(get: { configuration.provider[keyPath: path] ?? "" }, set: {
            let trimmed = $0.trimmingCharacters(in: .whitespacesAndNewlines)
            configuration.provider[keyPath: path] = trimmed.isEmpty ? nil : trimmed
        })
    }
    private func save(confirmMoonshotRegion: Bool = false) {
        do {
            #if CODERIM_RUST_ACCOUNTING
            var saved = configuration
            saved.bindEditedMoonshotKey(previousKey: loadedMoonshotKey, confirmingRegion: confirmMoonshotRegion)
            #else
            let saved = configuration
            #endif
            let issues = descriptor.credentials?.validateConfig(saved.provider) ?? []
            guard !issues.contains(where: { $0.severity == .error }) else {
                message = "Check the endpoint, region and required fields in the connection instructions."
                return
            }
            try ExtendedProviderConfigurationStore.save(saved)
            #if CODERIM_RUST_ACCOUNTING
            if descriptor.id == .moonshot {
                configuration = saved
                loadedMoonshotKey = saved.provider.apiKey
            }
            #endif
            NotchController.shared.providerConfigurationDidChange(localID)
            // A provider waiting for exactly this key connects now instead of staying "Enter your key".
            switch NotchController.shared.connectionState(for: localID) {
            case .needsKey?, .failed?: NotchController.shared.beginConnecting(localID)
            default: break
            }
            message = "Saved. Refreshing this provider…"
        } catch { message = error.localizedDescription }
    }
}
