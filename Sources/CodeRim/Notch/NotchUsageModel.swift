import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// How much to trust a provider's numbers. The UI never presents a derived or
/// manual figure as if a vendor had published it.
enum Fidelity: String, Codable, Equatable {
    case official
    case derived
    case manual

    /// Prefix shown in front of a percentage that we worked out ourselves.
    var qualifier: String { self == .official ? "" : "~" }
}

enum ProviderStatus: Equatable {
    case ok
    case stale(since: Date)
    case needsAuth
    /// macOS was asked for a credential that exists, and refused.
    case accessDenied
    case unsupported(String)
    case error(String)

    var isStale: Bool { if case .stale = self { return true }; return false }

    /// When the reading behind this status was actually taken.
    var staleSince: Date? { if case .stale(let since) = self { return since }; return nil }
}

#if CODERIM_RUST_ACCOUNTING
extension cr_quota_number {
    var displayText: String {
        switch Int(style) {
        case CR_QUOTA_WHOLE: return String(value)
        case CR_QUOTA_TENTHS: return "\(value / 10).\(value % 10)"
        case CR_QUOTA_BELOW_TENTH: return "<0.1"
        case CR_QUOTA_ABOVE_99_9: return ">99.9"
        default: return "—"
        }
    }
}
#endif

/// Use whole percents above one; below one, retain tenths so nonzero usage does not look unused and
/// used/left still sum correctly.
enum Percent {
    /// The two halves of a used-fraction, as display text.
    static func halves(for fraction: Double) -> (used: String, left: String) {
        #if CODERIM_RUST_ACCOUNTING
        let numbers = cr_quota_percent(fraction, true)
        return (numbers.used.displayText, numbers.left.displayText)
        #else
        let value = fraction * 100
        guard value.isFinite, value >= 0 else { return ("—", "—") }
        let fractional = (value > 0 && value < 1) || (value > 99 && value < 100)
        guard fractional else {
            // The left half derives from the *rounded* used half, not from the
            // raw value — 9.5% used is "10% Used · 90% left", because that is
            // how the dashboard the user is comparing against does the maths.
            guard let used = Int(exactly: value.rounded()) else { return ("—", "—") }
            return ("\(used)", "\(max(0, 100 - used))")
        }
        let left = max(0, 100 - value)
        // "<0.1" has no number to subtract from a hundred, so the far half
        // makes the same claim from its own end: ">99.9".
        return (small(value), left > 99.9 ? ">99.9" : small(left))
        #endif
    }

    /// One percentage, as display text — the ring's label.
    static func text(for fraction: Double) -> String {
        #if CODERIM_RUST_ACCOUNTING
        return cr_quota_percent(fraction, false).used.displayText
        #else
        let value = fraction * 100
        guard value.isFinite, value >= 0 else { return "—" }
        guard value > 0, value < 1 else {
            return Int(exactly: value.rounded()).map(String.init) ?? "—"
        }
        return small(value)
        #endif
    }

    static func remainingText(for fraction: Double) -> String {
        #if CODERIM_RUST_ACCOUNTING
        return cr_quota_percent(fraction, true).left.displayText
        #else
        return halves(for: fraction).left
        #endif
    }

    private static func small(_ value: Double) -> String {
        if value <= 0 { return "0" }
        let tenths = (value * 10).rounded() / 10
        if tenths < 0.1 { return "<0.1" }
        if tenths > 99.9 { return ">99.9" }
        // Fixed locale: the decimal point is not up to the system settings,
        // any more than "%" is.
        return String(format: "%.1f", locale: Locale(identifier: "en_US_POSIX"), tenths)
    }
}

/// One metered window a provider exposes — Claude has two (the rolling session
/// and the longer all-models window), others have one.
struct LimitWindow: Identifiable, Codable, Equatable {
    let id: String
    let group: String?
    let label: String
    /// 0...1+, where 1 means the limit is spent. Nil when the provider reports
    /// what is left but never says what the limit was — Perplexity does exactly
    /// this, and a percentage would have to invent the denominator.
    let usedFraction: Double?
    /// How many are left, when that is what the provider reports.
    let remaining: Int?
    /// How many have been spent, when the provider counts up rather than down
    /// and never states the ceiling. Cursor does this.
    let used: Int?
    /// Nil when the provider does not say when the window rolls over.
    let resetsAt: Date?

    /// Exact cycle length when known; optional to keep older archives readable.
    let duration: TimeInterval?
    /// Provider-rendered monetary or non-quota values; never invent an integer denominator.
    var displayValue: String? = nil

    init(id: String, group: String? = nil, label: String, usedFraction: Double? = nil,
         remaining: Int? = nil, used: Int? = nil, resetsAt: Date? = nil,
         duration: TimeInterval? = nil, displayValue: String? = nil) {
        self.id = id
        self.group = group
        self.label = label
        self.usedFraction = usedFraction
        self.remaining = remaining
        self.used = used
        self.resetsAt = resetsAt
        self.duration = duration
        self.displayValue = displayValue
    }

    /// Compact counts at 10,000 so large token totals fit a 44pt ring while small request/credit counts
    /// stay exact.
    static func compact(_ count: Int) -> String {
        if count < 10_000 { return "\(count)" }
        if count < 1_000_000 { return "\(count / 1_000)k" }
        return String(format: "%.1fM", Double(count) / 1_000_000)
    }

    var countOrDisplayText: String {
        if let displayValue { return displayValue.count <= 10 ? displayValue : "…" }
        if let remaining { return Self.compact(remaining) }
        if let used { return Self.compact(used) }
        return "—"
    }

    /// What the tooltip says on the line under the bar.
    var summary: String {
        if let displayValue { return displayValue }
        if let usedFraction {
            // Show both used and remaining so vendor conventions do not make equivalent readings appear
            // inconsistent.
            let halves = Percent.halves(for: usedFraction)
            return "\(halves.used)% Used · \(halves.left)% left"
        }
        if let remaining {
            return remaining == 1 ? "1 left" : "\(Self.compact(remaining)) left"
        }
        if let used {
            return used == 1 ? "1 used" : "\(Self.compact(used)) used"
        }
        return "No reading"
    }
}

/// A capability may be blocked while the headline allowance still has room; surface both readings.
struct UsageBlock: Equatable {
    /// What is paused, in the vendor's own terms.
    let reason: String
    /// When it lifts, where the vendor says.
    let resetsAt: Date?

    /// The line the tooltip leads with.
    func summary(now: Date = Date(), calendar: Calendar = .current) -> String {
        guard let resetsAt, resetsAt > now else { return reason }
        let style: ResetCopy.DateTextStyle = ResetCopy.daysApart(from: now, to: resetsAt, calendar: calendar) >= 1
            ? .weekdayTime : .time
        return "\(reason) until \(ResetCopy.dateText(resetsAt, calendar: calendar, style: style))"
    }
}

struct ProviderSnapshot: Identifiable, Equatable {
    let id: String
    let displayName: String
    let glyph: ProviderGlyph
    let fidelity: Fidelity
    var status: ProviderStatus
    let windows: [LimitWindow]
    /// Which window the ring means, declared by the provider rather than left to
    /// position. Without it the headline is "whichever window happens to be
    /// first", and a window dropping out of the response silently promotes
    /// another one — the ring keeps its shape and quietly changes its subject.
    var headlineID: String?
    /// Set when something is blocked right now. Deliberately separate from the
    /// windows: it is not a measurement, it is a door being shut.
    var block: UsageBlock?
    /// Tokens this provider has spent on this Mac today, when CodeRim's own
    /// local accounting has a figure. Shown in the tooltip — the "how much have
    /// I used" the ring's percentage does not give. `nil` for the borrowed-
    /// credential providers, which CodeRim does not meter locally.
    var todaysTokens: Int?
    /// Live local state, updated without fetching or replacing account quotas.
    var localTokenUsage: LocalTokenUsage?

    var showsLocalTokens: Bool {
        localTokenUsage != nil || todaysTokens != nil || id == "codex" || id == "claude"
    }

    // Provider-reported token counts can have a different scope. Only local
    // transcript readings (including their loading state) get the local help.
    var localTokenScopeHelp: String? {
        guard localTokenUsage != nil || id == "codex" || id == "claude" else { return nil }
        return LocalTokenUsage.scopeHelp
    }

    func localTokenText(style: TokenNumberStyle) -> String {
        if let localTokenUsage { return localTokenUsage.text(style: style) }
        if let todaysTokens { return NotchNumberFormatting.count(todaysTokens, style: style) + " tokens" }
        return "Loading…"
    }
    /// Provider-reported plan only; absence is never inferred from usage.
    var accountPlan: String?
    /// The account this reading was taken for (`NotchProvider.accountIdentity()`), stamped by the
    /// store. Keeps per-account state — such as which alerts were already sent — apart.
    var accountIdentity: String?

    /// Match the label’s trimming rules without formatting a string during layout.
    var hasAccountPlan: Bool {
        guard let accountPlan else { return false }
        let whitespace = CharacterSet.whitespacesAndNewlines
        return accountPlan.unicodeScalars.contains { !whitespace.contains($0) }
    }

    var accountPlanLabel: String? {
        guard let plan = accountPlan?.trimmingCharacters(in: .whitespacesAndNewlines), !plan.isEmpty else { return nil }
        return plan == plan.lowercased() ? plan.replacingOccurrences(of: "_", with: " ").capitalized : plan
    }

    var namedWindowGroupCount: Int {
        var count = 0
        for index in windows.indices {
            guard let group = windows[index].group else { continue }
            if index == 0 || windows[index - 1].group != group { count += 1 }
        }
        return count
    }

    /// Use the provider’s declared primary window, not whichever is most constrained. If absent, show
    /// no headline rather than relabelling another window.
    var headlineIndex: Int? {
        guard let headlineID else { return windows.isEmpty ? nil : 0 }
        return windows.firstIndex { $0.id == headlineID }
    }

    var headline: LimitWindow? { headlineIndex.map { windows[$0] } }
    var usedFraction: Double? {
        guard let index = headlineIndex else { return nil }
        return windows[index].usedFraction
    }

    /// What the cell prints under the ring.
    var headlineText: String {
        guard let index = headlineIndex else { return "—" }
        if let used = windows[index].usedFraction { return Percent.text(for: used) + "%" }
        return windows[index].countOrDisplayText
    }

    /// True when there is no reading to show — the cell draws an empty ring and
    /// a dash rather than an authoritative-looking 0%.
    var hasReading: Bool { !windows.isEmpty }

    /// How many windows are count-only (no fraction, no bar) — they render as
    /// single-line rows and take less vertical space than full bar rows.
    var compactRowCount: Int {
        var count = 0
        for window in windows where window.usedFraction == nil && window.used != nil {
            count += 1
        }
        return count
    }

    /// A ring can only be drawn when the provider said what the limit was.
    var ringFraction: Double? { usedFraction }

    /// Signing in means something different per provider, so the prompt has to
    /// say which door to knock on.
    private var authPrompt: String {
        #if CODERIM_RUST_ACCOUNTING
        switch id {
        case "codex": return "Sign in with Codex or select a saved account in CodeRim"
        case "claude": return "Connect Claude Code in CodeRim Settings"
        case "copilot": return "Connect GitHub in CodeRim Settings to read Copilot usage"
        case "ollama": return "Enter an Ollama API key in Settings ▸ Notch, or export OLLAMA_API_KEY"
        case "ollama-local": return "Start Ollama to monitor your local models"
        case "cursor", "gemini", "glm", "grok", "opencode", "commandcode", "wayfinder":
            return "Open this provider in CodeRim Settings to connect"
        default: return "Sign in to \(displayName) to read your usage"
        }
        #else
        switch id {
        case "claude":     return "Sign in to Claude Code to read your usage"
        case "cursor":     return "Sign in to Cursor in the editor"
        case "codex":      return "Sign in to Codex to read your usage"
        case "gemini":     return "Sign in to Antigravity to read your usage"
        case "glm":        return "Set up a GLM Coding Plan key for a coding tool to read your usage"
        case "grok":       return "Run grok login to read your Grok Build usage"
        case "copilot":    return "Sign in with GitHub CLI to read your Copilot usage"
        case "opencode":   return "Connect the Go plan in OpenCode to read your usage"
        case "commandcode": return "Sign in with the Command Code app to read your usage"
        // Two Ollamas, and they are stuck for different reasons: the hosted
        // one wants a key, the local one wants the daemon running.
        case "ollama":       return "Enter an Ollama API key in Settings, or export OLLAMA_API_KEY"
        case "ollama-local": return "Start Ollama to monitor your local models"
        default:           return "Sign in to \(displayName) to read your usage"
        }
        #endif
    }

    /// What the tooltip says instead of limit rows when there is nothing to show.
    var statusMessage: String? {
        if hasReading { return nil }
        switch status {
        case .needsAuth:      return authPrompt
        case .accessDenied:
            // Says what happened and what fixes it. "Sign in to Claude Code"
            // would send someone who *is* signed in to fix the wrong thing.
            return "CodeRim was refused access to \(displayName)'s saved "
                 + "login. Click this ring to ask again, and choose Always Allow."
        case .unsupported(let why): return why
        case .error(let why): return "Couldn't read usage — \(why)"
        case .ok: return "Connected; this account did not report usage or a quota."
        case .stale(let since): return Self.staleMessage(since: since)
        }
    }

    /// A reading that never arrived reads differently from one that has gone
    /// old. The second must say how old, so a number from twelve minutes ago is
    /// never mistaken for "nothing used" or for a first load still in flight.
    static func staleMessage(since: Date, now: Date = Date()) -> String {
        // `.distantPast` is the placeholder for "nothing has been read yet".
        if since <= Date(timeIntervalSince1970: 0) { return "Waiting for the first reading…" }
        return "Last read \(ElapsedCopy.ago(since: since, now: now)) · refresh failed"
    }
}
