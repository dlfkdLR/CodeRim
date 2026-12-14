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

    struct Reading {
        let usedFraction: Double?
        let text: String
        let mode: NotchPercentageMode

        var accessibleText: String {
            guard usedFraction?.isFinite == true else { return text }
            return "\(text) \(mode.title.lowercased())"
        }
    }

    func text(for snapshot: ProviderSnapshot) -> String {
        reading(for: snapshot).text
    }

    func accessibleReading(for snapshot: ProviderSnapshot) -> String {
        reading(for: snapshot).accessibleText
    }

    /// Consult the cell's number preference only when a count is displayed.
    func reading(for snapshot: ProviderSnapshot,
                 countStyle: @autoclosure () -> TokenNumberStyle? = nil) -> Reading {
        guard let index = snapshot.headlineIndex else {
            return Reading(usedFraction: nil, text: "—", mode: self)
        }
        let used = snapshot.windows[index].usedFraction
        let text: String
        if let used {
            if used.isFinite {
                let value = max(0, used)
                text = (self == .used ? Percent.text(for: value) : Percent.remainingText(for: value)) + "%"
            } else {
                text = "—"
            }
        } else if let count = snapshot.windows[index].remaining ?? snapshot.windows[index].used,
                  let style = countStyle() {
            text = NotchNumberFormatting.count(count, style: style)
        } else {
            text = snapshot.windows[index].countOrDisplayText
        }
        return Reading(usedFraction: used, text: text, mode: self)
    }
}
