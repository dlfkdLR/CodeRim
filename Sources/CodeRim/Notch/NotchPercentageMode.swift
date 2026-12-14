import Foundation

/// Changes the reading and ring sweep together. Warning colours still describe
/// the actual consumption, so a nearly empty allowance remains a warning.
enum NotchPercentageMode: String, CaseIterable, Identifiable {
    case used
    case remaining

    var id: String { rawValue }
    var title: String { self == .used ? "Used" : "Remaining" }

    func fraction(for usedFraction: Double?) -> Double? {
        guard let usedFraction, usedFraction.isFinite else { return nil }
        return self == .used ? max(0, usedFraction) : max(0, 1 - max(0, usedFraction))
    }

    func text(for snapshot: ProviderSnapshot) -> String {
        reading(for: snapshot, accessible: false)
    }

    func accessibleReading(for snapshot: ProviderSnapshot) -> String {
        reading(for: snapshot, accessible: true)
    }

    private func reading(for snapshot: ProviderSnapshot, accessible: Bool) -> String {
        guard let index = snapshot.headlineIndex else { return "—" }
        guard let used = snapshot.windows[index].usedFraction else { return snapshot.windows[index].countOrDisplayText }
        guard used.isFinite else { return "—" }
        let value = max(0, used)
        let text = (self == .used ? Percent.text(for: value) : Percent.remainingText(for: value)) + "%"
        return accessible ? "\(text) \(title.lowercased())" : text
    }
}
