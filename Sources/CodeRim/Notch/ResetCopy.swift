import Foundation
import os
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

enum ResetTimeFormat: String, CaseIterable, Identifiable {
    case automatic
    case remaining

    var id: String { rawValue }

    var title: String {
        switch self {
        case .automatic: return "Reset date"
        case .remaining: return "Time remaining"
        }
    }

    var explanation: String {
        switch self {
        case .automatic:
            return "Minutes under an hour; otherwise the reset date and time."
        case .remaining:
            return "Time until usage resets, such as 3 Days 3h or 3h 20m."
        }
    }
}

/// "Resets in 51 min" under an hour, "Resets Thu 12:00 AM" within the week,
/// "Resets Sep 28" beyond it.
enum ResetCopy {
    static func text(for resetsAt: Date, now: Date = Date(), calendar: Calendar = .current,
                     format: ResetTimeFormat = .automatic) -> String {
        let seconds = resetsAt.timeIntervalSince(now)
        #if CODERIM_RUST_ACCOUNTING
        let reset = cr_quota_reset_time(seconds, format == .remaining)
        switch Int(reset.kind) {
        case CR_QUOTA_CALENDAR: break
        case CR_QUOTA_MINUTES: return "Resets in \(reset.amount) min"
        case CR_QUOTA_HOURS: return "Resets in \(reset.amount)h \(reset.remainder)m"
        case CR_QUOTA_DAY_COUNT: return "Resets in \(reset.amount) \(reset.amount == 1 ? "Day" : "Days") \(reset.remainder)h"
        case CR_QUOTA_RESETTING: return "Resetting…"
        default: return "Reset time unavailable"
        }
        #else
        guard seconds.isFinite, let roundedMinutes = Int(exactly: (seconds / 60).rounded()) else {
            return "Reset time unavailable"
        }
        guard seconds > 0 else { return "Resetting…" }

        if format == .remaining {
            let minutes = max(1, roundedMinutes)
            let hours = minutes / 60
            let days = hours / 24
            if days > 0 {
                return "Resets in \(days) \(days == 1 ? "Day" : "Days") \(hours % 24)h"
            }
            if hours > 0 {
                return "Resets in \(hours)h \(minutes % 60)m"
            }
            return "Resets in \(minutes) min"
        }

        // Rounding, not truncation, so 50m40s reads as 51 rather than 50. A
        // value that rounds up to 60 falls through to the absolute form, so
        // "Resets in 60 min" never appears.
        let minutes = roundedMinutes
        if minutes < 60 {
            return "Resets in \(max(1, minutes)) min"
        }

        #endif

        // A weekday identifies the reset only inside the coming week.
        let style: DateTextStyle = daysApart(from: now, to: resetsAt, calendar: calendar) >= 7
            ? .monthDay : .weekdayTime
        return "Resets \(dateText(resetsAt, calendar: calendar, style: style))"
    }

    enum DateTextStyle: Hashable { case time, weekdayTime, monthDay }

    private struct DateFormats {
        var calendar: Calendar?
        var locale: Locale?
        var timeZone: TimeZone?
        var byStyle: [DateTextStyle: DateFormatter] = [:]
    }

    // A single calendar and locale serve the three displayed patterns. A locale change
    // can update the user's clock preferences without changing its identifier.
    private static let formatters = {
        let cache = OSAllocatedUnfairLock(initialState: DateFormats())
        for name in [NSLocale.currentLocaleDidChangeNotification, .NSSystemTimeZoneDidChange] {
            _ = NotificationCenter.default.addObserver(forName: name, object: nil, queue: nil) { _ in
                cache.withLock { $0 = DateFormats() }
            }
        }
        return cache
    }()

    static func dateText(_ date: Date, calendar: Calendar, style: DateTextStyle) -> String {
        let locale = calendar.locale ?? .current
        // An autoupdating calendar can resolve a new zone while comparing equal to itself.
        let timeZone = calendar.timeZone
        let formatter = formatters.withLock { current in
            if current.calendar != calendar || current.locale != locale || current.timeZone != timeZone {
                current = DateFormats(calendar: calendar, locale: locale, timeZone: timeZone)
            }
            if let formatter = current.byStyle[style] { return formatter }
            let formatter = DateFormatter()
            formatter.calendar = calendar
            formatter.timeZone = timeZone
            formatter.locale = locale
            switch style {
            case .monthDay: formatter.setLocalizedDateFormatFromTemplate("MMM d")
            // Preserve the literal colon while localizing the weekday and day period.
            case .weekdayTime: formatter.dateFormat = "E h:mm a"
            case .time: formatter.dateFormat = "h:mm a"
            }
            current.byStyle[style] = formatter
            return formatter
        }
        return formatter.string(from: date)
    }

    /// Whole days between two instants, counted by calendar day rather than by
    /// dividing seconds — so a clock change cannot shift the answer.
    static func daysApart(from: Date, to: Date, calendar: Calendar = .current) -> Int {
        let start = calendar.startOfDay(for: from)
        let end = calendar.startOfDay(for: to)
        return calendar.dateComponents([.day], from: start, to: end).day ?? 0
    }
}
