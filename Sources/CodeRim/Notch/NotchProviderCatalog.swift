import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// The notch's providers by id and display name, in the order
/// `NotchController` registers them. One list so the Settings pane's
/// per-provider controls do not drift from what actually runs.
enum NotchProviderCatalog {
    static let all: [(id: String, name: String)] = [
        ("codex", "Codex"),
        ("claude", "Claude Code"),
        ("copilot", "GitHub Copilot"),
        ("cursor", "Cursor"),
        ("grok", "Grok"),
        ("opencode", "OpenCode Go"),
        ("commandcode", "Command Code"),
        ("glm", "GLM"),
        ("ollama", "Ollama Cloud"),
        ("gemini", "Antigravity"),
        ("ollama-local", "Ollama Local"),
    ] + ExtendedProviderCatalog.additions.map { (ExtendedProviderCatalog.localID($0.id), $0.metadata.displayName) }

    #if CODERIM_RUST_ACCOUNTING
    private static let registeredRanks: [String: UInt16] = {
        guard all.count <= 4096 else { return [:] }
        var ranks: [String: UInt16] = [:]
        for (index, entry) in all.enumerated() {
            guard ranks.updateValue(UInt16(index), forKey: entry.id) == nil else { return [:] }
        }
        return ranks
    }()
    #endif

    static func ordered(by preferences: [String]) -> [(id: String, name: String)] {
        guard !preferences.isEmpty else { return all }
        #if CODERIM_RUST_ACCOUNTING
        if !registeredRanks.isEmpty {
            let ranks: [UInt16]
            if preferences.count <= 4096 {
                ranks = preferences.map { registeredRanks[$0] ?? UInt16.max }
            } else {
                // A restored list can contain arbitrarily many obsolete or repeated IDs.
                // Only the first occurrence of each registered provider can affect the result.
                var seen: Set<UInt16> = []
                var first: [UInt16] = []
                for id in preferences {
                    if let rank = registeredRanks[id], seen.insert(rank).inserted {
                        first.append(rank)
                        if first.count == all.count { break }
                    }
                }
                guard !first.isEmpty else { return all }
                ranks = first
            }
            var positions = [UInt16](repeating: 0, count: all.count)
            if cr_order_registered_providers(ranks, ranks.count, UInt16(all.count), &positions) != 0 {
                return positions.map { all[Int($0)] }
            }
        }
        #endif
        return all.enumerated().sorted { lhs, rhs in
            let li = preferences.firstIndex(of: lhs.element.id) ?? Int.max
            let ri = preferences.firstIndex(of: rhs.element.id) ?? Int.max
            return li != ri ? li < ri : lhs.offset < rhs.offset
        }.map(\.element)
    }

    /// A drop keeps every saved entry, including inactive profiles and duplicates.
    /// Missing rows always follow registration order, so no ranked display rows are needed.
    static func moving(_ moved: String, before target: String, in order: [String]) -> [String]? {
        guard moved != target else { return nil }
        var ids = order
        var missing = Set(all.lazy.map(\.id))
        missing.subtract(order)
        for entry in all where missing.remove(entry.id) != nil { ids.append(entry.id) }
        guard let from = ids.firstIndex(of: moved) else { return nil }
        ids.remove(at: from)
        guard let to = ids.firstIndex(of: target) else { return nil }
        ids.insert(moved, at: to)
        return ids
    }

    /// The mark for a provider id, known without building the provider — so the
    /// Settings list draws the right glyph before the notch is configured.
    static func glyph(for id: String) -> ProviderGlyph {
        switch id {
        case "codex":       return .openai
        case "claude":      return .claude
        case "copilot":     return .copilot
        case "cursor":      return .cursor
        case "grok":        return .grok
        case "opencode":    return .opencode
        case "commandcode": return .commandcode
        case "glm":         return .glm
        case "ollama":      return .ollama
        case "ollama-local": return .ollamaLocal
        case "gemini":      return .antigravity
        case "gemini-api", "gemini-cli":  return .geminiSpark
        default:            return ProviderGlyph(rawValue: "provider:\(id)") ?? .third
        }
    }
}
