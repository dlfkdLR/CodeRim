import Combine
import SwiftUI

/// Selection lives with the window controller so requests made before SwiftUI
/// subscribes or while the window is closed are retained.
@MainActor
final class SettingsNavigation: ObservableObject {
    struct Selection {
        let category: SettingsCategory?
        let providerDetailID: String?
    }

    private lazy var routeWillChange = objectWillChange
    private let route = CurrentValueSubject<Selection, Never>(Selection(category: .usage, providerDetailID: nil))
    private var pendingSelection: Selection?
    var selections: AnyPublisher<Selection, Never> { route.eraseToAnyPublisher() }
    var category: SettingsCategory? { route.value.category }
    var providerDetailID: String? { route.value.providerDetailID }
    @Published var columnVisibility: NavigationSplitViewVisibility = .all

    func select(_ pane: SettingsPane) {
        switch pane {
        case .category(let category): update(category: category, provider: nil)
        case .provider(let provider): update(category: .providers, provider: provider.rawValue)
        case .notchProvider(let id): update(category: .providers, provider: id)
        }
    }

    func setProviderDetail(_ id: String?) {
        update(category: nil, provider: id)
    }

    private func update(category: SettingsCategory?, provider: String?) {
        let old = pendingSelection ?? route.value
        let nextCategory = category ?? old.category
        if nextCategory == old.category {
            // Provider IDs are persisted identifiers. Preserve different UTF-8 spellings
            // of canonically equivalent Swift strings, including a change from nil to "".
            switch (old.providerDetailID, provider) {
            case (nil, nil): return
            case let (old?, new?) where old.utf8.elementsEqual(new.utf8): return
            default: break
            }
        }
        let next = Selection(category: nextCategory, providerDetailID: provider)
        // A synchronous observer can request a new pane while SwiftUI is being invalidated.
        // Deliver the last requested selection once, after all will-change observers return.
        if pendingSelection != nil {
            pendingSelection = next
            return
        }
        pendingSelection = next
        routeWillChange.send()
        let selected = pendingSelection ?? next
        pendingSelection = nil
        route.send(selected)
    }
}

/// Shared settings that are not tied to one service. Per-provider settings
/// (account, limits, local data, analytics options) live in `SettingsPane.provider`.
enum SettingsCategory: String, CaseIterable, Identifiable, Hashable {
    case general
    case usage
    case providers
    case notch
    case advanced
    case about

    var id: Self { self }

    var title: String {
        switch self {
        case .general: "General"
        case .usage: "Usage"
        case .providers: "Providers"
        case .notch: "Notch"
        case .advanced: "Diagnostics"
        case .about: "Information"
        }
    }

    var systemImage: String {
        switch self {
        case .general: "gearshape"
        case .usage: "chart.bar.xaxis"
        case .providers: "person.crop.circle.fill"
        case .notch: "inset.filled.topthird.rectangle"
        case .advanced: "slider.horizontal.3"
        case .about: "info.circle"
        }
    }

    var chipTint: Color {
        switch self {
        case .general: .gray
        case .usage: .blue
        case .providers: .indigo
        case .notch: .teal
        case .advanced: .pink
        case .about: .gray
        }
    }
}

/// One selectable entry in the settings sidebar: a shared category, one of the
/// two fully-metered providers (Codex, Claude — local token accounting), or one
/// of the notch's borrowed-credential providers (limits only).
enum SettingsPane: Hashable, Identifiable {
    case category(SettingsCategory)
    case provider(UsageProvider)
    case notchProvider(id: String)

    var id: String {
        switch self {
        case .category(let category): "category.\(category.rawValue)"
        case .provider(let provider): "provider.\(provider.rawValue)"
        case .notchProvider(let id): "notchProvider.\(id)"
        }
    }

    var title: String {
        switch self {
        case .category(let category): category.title
        case .provider(let provider): provider.title
        case .notchProvider(let id):
            NotchProviderCatalog.all.first { $0.id == id }?.name ?? id.capitalized
        }
    }

    var systemImage: String {
        switch self {
        case .category(let category): category.systemImage
        case .provider(let provider): provider.symbol
        case .notchProvider: "circle.dotted"
        }
    }

    var chipTint: Color {
        switch self {
        case .category(let category): category.chipTint
        case .provider(let provider): provider == .codex ? .green : .orange
        case .notchProvider: .secondary
        }
    }

    /// The notch providers that are not already covered by a `.provider` pane.
    static var notchOnly: [SettingsPane] {
        NotchProviderCatalog.all
            .filter { $0.id != "codex" && $0.id != "claude" }
            .map { SettingsPane.notchProvider(id: $0.id) }
    }

    static var allCases: [SettingsPane] {
        SettingsCategory.allCases.map(SettingsPane.category)
            + UsageProvider.allCases.map(SettingsPane.provider)
            + notchOnly
    }

    func matches(_ query: String) -> Bool {
        let trimmed = query.trimmingCharacters(in: .whitespaces)
        guard !trimmed.isEmpty else { return true }
        if title.localizedCaseInsensitiveContains(trimmed) { return true }
        if case .provider(let provider) = self {
            return provider.tabTitle.localizedCaseInsensitiveContains(trimmed)
        }
        return false
    }
}
