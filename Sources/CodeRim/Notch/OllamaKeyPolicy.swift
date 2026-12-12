import Foundation

/// The Settings field and the direct setter share one rule. Only Remove can delete a key.
enum OllamaKeyPolicy {
    enum Intent { case submit, remove, assign }
    enum Display { case keep, stored, absent, saveFailed, removeFailed }

    static func resolve(environmentKey: String?, readStored: () -> String?) -> String? {
        // Environment values are used verbatim. Only the editable draft is trimmed.
        if let environmentKey, !environmentKey.isEmpty { return environmentKey }
        return readStored()
    }

    static func canSubmit(_ draft: String) -> Bool {
        !draft.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty
    }

    static func edit(_ intent: Intent, draft: String, write: (String) -> Bool, remove: () -> Bool)
        -> (succeeded: Bool, display: Display) {
        if intent == .remove {
            let removed = remove()
            return (removed, removed ? .absent : .removeFailed)
        }
        let trimmed = draft.trimmingCharacters(in: .whitespacesAndNewlines)
        guard !trimmed.isEmpty else { return (false, .keep) }
        let saved = write(trimmed)
        if intent == .assign { return (saved, .keep) }
        return (saved, saved ? .stored : .saveFailed)
    }
}
