import SwiftUI
#if CODERIM_RUST_MOBILE_FROM_SOURCE
import CCodeRimMobile

/// Follow the original system timeline and skip ticks that repeat the same label.
struct RelayRefreshSchedule: TimelineSchedule {
    let anchor: Date
    let lastRefresh: Date?

    func entries(from startDate: Date, mode: Mode) -> Entries {
        var seconds = PeriodicTimelineSchedule(from: anchor, by: 1).entries(from: startDate, mode: mode)
        let first = seconds.next()
        return Entries(seconds: seconds, upcoming: first, lastRefresh: lastRefresh)
    }

    struct Entries: Sequence, IteratorProtocol {
        var seconds: PeriodicTimelineSchedule.Entries
        var upcoming: Date?
        let lastRefresh: Date?

        mutating func next() -> Date? {
            guard let current = upcoming else { return nil }
            upcoming = nil
            guard let lastRefresh else { return current }
            let displayed = cr_mobile_dashboard_display_seconds(current.timeIntervalSince(lastRefresh))
            // Use dates from the system iterator even across floating-point precision boundaries.
            // Limit lookahead to one minute if the wall clock moved behind the last refresh.
            for _ in 0..<60 {
                guard let tick = seconds.next() else { break }
                upcoming = tick
                if cr_mobile_dashboard_display_seconds(tick.timeIntervalSince(lastRefresh)) != displayed { break }
            }
            return current
        }
    }
}
#endif

/// Welcome until paired, then the dashboard with Settings one tap away.
struct MobileRootView: View {
    @ObservedObject var model: MobileAppModel
    @State private var path = NavigationPath()

    var body: some View {
        NavigationStack(path: $path) {
            Group {
                if model.signedIn { MobileDashboardView(model: model) } else { MobileWelcomeView(model: model) }
            }
            .navigationDestination(for: MobileRoute.self) { route in
                switch route {
                case .settings: MobileSettingsView(model: model)
                case .showing: MobileIslandProviderPicker(model: model)
                case .computers: MobileDevicePicker(model: model)
                }
            }
        }
        // A tap you can feel when pairing works; nothing when a poll fails in the background.
        .sensoryFeedback(.success, trigger: model.signedIn) { old, new in !old && new }
        // Tapping the Island opens the dashboard, wherever the app was left.
        .onChange(of: model.dashboardRequest) { _, _ in path = NavigationPath() }
        .onChange(of: model.signedIn) { _, _ in path = NavigationPath() }
    }
}

enum MobileRoute: Hashable { case settings, showing, computers }

/// Only snapshot-dependent fields are cached. Date-based stale and reset labels remain live.
struct MobileDashboardPresentation {
    static let empty = Self(devices: [], catalogue: [], state: .disconnected)

    let online: Int
    let headline: String
    let subtitle: String
    let providerNames: [String]
    let showsUsage: Bool
    let showsTokens: Bool
    let drawsQuota: Bool

    init(devices: [MobileDevice], catalogue: [MobileProviderOption], state: MobileActivityState) {
        let onlineCount = devices.reduce(into: 0) { if $1.online { $0 += 1 } }
        online = onlineCount
        let count = devices.count == 1 ? "1 computer" : "\(devices.count) computers"
        subtitle = devices.isEmpty ? "Open Settings to pair a Mac or Windows PC." : "\(count) · \(onlineCount) online"
        let provider = state.providers.first
        let hasWindows = provider?.windows.isEmpty == false
        let hasTokens = provider?.todayTokens != nil
        let readableTokens = provider?.localState == "ready" || provider?.localState == "partial"
        drawsQuota = provider.map { !$0.windows.isEmpty && (IslandReading.drawsQuota($0.state) || $0.state == "stale") } ?? false
        #if CODERIM_RUST_MOBILE_FROM_SOURCE
        var labels = DashboardLabels(sessions: state.sessions, catalogue: catalogue, focused: state.providers)
        if !devices.isEmpty { labels.names.reserveCapacity(state.sessions.count) }
        let plan = withUnsafeMutablePointer(to: &labels) { pointer in
            cr_mobile_dashboard_projection(devices.count, onlineCount, Int64(state.workingCount), Int64(state.waitingCount),
                                           hasWindows, hasTokens, readableTokens, state.sessions.count, pointer) { context, row, source in
                context!.assumingMemoryBound(to: DashboardLabels.self).pointee.resolve(row, source)
            }
        }
        providerNames = labels.names
        showsUsage = plan.usage
        showsTokens = plan.tokens
        switch Int(plan.headline) {
        case CR_DASH_EMPTY: headline = "Add a computer"
        case CR_DASH_ASLEEP: headline = "Computers are asleep"
        case CR_DASH_WAITING: headline = state.waitingCount == 1 ? "A task needs you" : "\(state.waitingCount) tasks need you"
        case CR_DASH_WORKING: headline = state.workingCount == 1 ? "1 task running" : "\(state.workingCount) tasks running"
        default: headline = "All quiet"
        }
        #else
        if devices.isEmpty { headline = "Add a computer" }
        else if onlineCount == 0 { headline = "Computers are asleep" }
        else if state.waitingCount > 0 { headline = state.waitingCount == 1 ? "A task needs you" : "\(state.waitingCount) tasks need you" }
        else if state.workingCount > 0 { headline = state.workingCount == 1 ? "1 task running" : "\(state.workingCount) tasks running" }
        else { headline = "All quiet" }
        showsUsage = hasWindows || hasTokens
        showsTokens = hasTokens && readableTokens
        providerNames = devices.isEmpty ? [] : state.sessions.map { session in
            catalogue.first { $0.id == session.providerID }?.name
                ?? state.providers.first { $0.id == session.providerID }?.name ?? session.providerID
        }
        #endif
    }
}

#if CODERIM_RUST_MOBILE_FROM_SOURCE
private struct DashboardLabels {
    let sessions: [MobileSession]
    let catalogue: [MobileProviderOption]
    let focused: [MobileProvider]
    var names: [String] = []
    var usedRawID = false

    mutating func resolve(_ row: Int, _ source: UInt8) -> Bool {
        let id = sessions[row].providerID
        switch Int(source) {
        case CR_DASH_REPEAT:
            guard id == sessions[row - 1].providerID else { return false }
            // Keep each session's original Unicode spelling when its raw ID is displayed.
            names.append(usedRawID ? id : names[row - 1])
        case CR_DASH_CATALOG:
            guard let item = catalogue.first(where: { $0.id == id }) else { return false }
            names.append(item.name)
            usedRawID = false
        case CR_DASH_FOCUS:
            guard let item = focused.first(where: { $0.id == id }) else { return false }
            names.append(item.name)
            usedRawID = false
        default:
            names.append(id)
            usedRawID = true
        }
        return true
    }
}
#endif

/// What the connected computers are doing right now: the Island, its tasks and usage.
struct MobileDashboardView: View {
    @ObservedObject var model: MobileAppModel
    @State private var scanning = false
    private var state: MobileActivityState { model.state }
    private var provider: MobileProvider? { state.providers.first }

    var body: some View {
        let presentation = model.dashboard
        return ScrollView {
            VStack(alignment: .leading, spacing: 20) {
                header(presentation)
                if let notice = model.serverNotice { relayNotice(notice) }
                if model.devices.isEmpty { addComputer } else {
                    islandCard
                    if !model.activityActive { islandButton }
                    usageSummary(presentation)
                    tasks(presentation)
                }
                if let error = model.errorMessage {
                    Label(error, systemImage: "exclamationmark.circle.fill")
                        .font(.footnote).foregroundStyle(.red)
                        .frame(maxWidth: .infinity, alignment: .leading)
                        .padding(14)
                        .background(Color.red.opacity(0.1), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
                }
                updated
            }
            .padding(.horizontal, 18).padding(.bottom, 24)
        }
        .background(Color(.systemGroupedBackground))
        .refreshable { await model.refresh() }
        .sheet(isPresented: $scanning) { MobileQRScanner { link in Task { await model.connect(link) } } }
        .navigationTitle("CodeRim")
        .navigationBarTitleDisplayMode(.inline)
        .toolbar {
            ToolbarItem(placement: .topBarTrailing) {
                NavigationLink(value: MobileRoute.settings) {
                    Image(systemName: "gearshape").accessibilityLabel("Settings")
                }
            }
        }
    }

    // MARK: Header

    private func header(_ presentation: MobileDashboardPresentation) -> some View {
        HStack(spacing: 12) {
            VStack(alignment: .leading, spacing: 4) {
                Text(presentation.headline).font(.system(.title2, design: .rounded, weight: .bold))
                HStack(spacing: 7) {
                    if presentation.online > 0 { LiveDot() }
                    Text(presentation.subtitle).font(.subheadline).foregroundStyle(.secondary)
                }
            }
            Spacer(minLength: 0)
        }
        .padding(.top, 8)
        .accessibilityElement(children: .combine)
    }
    // MARK: Notices

    /// The shared relay is rationing its free daily allowance. Settings has always said so; the
    /// screen people actually open should too.
    private func relayNotice(_ text: String) -> some View {
        Label(text, systemImage: "hourglass")
            .font(.footnote).foregroundStyle(.orange)
            .frame(maxWidth: .infinity, alignment: .leading)
            .padding(14)
            .background(Color.orange.opacity(0.12), in: RoundedRectangle(cornerRadius: 14, style: .continuous))
            .accessibilityIdentifier("dashboard-relay-notice")
    }

    /// With no computer there is nothing to show, so the one thing to do is offered here.
    private var addComputer: some View {
        VStack(alignment: .leading, spacing: 14) {
            Text("Nothing is connected yet.").font(.headline)
            Text("On your Mac or Windows PC, open CodeRim → Settings → iPhone and choose Connect iPhone. Then scan the code it shows.")
                .font(.subheadline).foregroundStyle(.secondary)
            Button { scanning = true } label: {
                Label("Scan QR code", systemImage: "qrcode.viewfinder")
                    .font(.headline).frame(maxWidth: .infinity)
            }
            .buttonStyle(PrimaryCapsuleButtonStyle())
            .disabled(model.busy)
            .accessibilityIdentifier("dashboard-scan")
        }
        .padding(18)
        .frame(maxWidth: .infinity, alignment: .leading)
        .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 22, style: .continuous))
    }

    // MARK: Island

    /// The same view the Island shows when expanded, so the app and the Island never disagree.
    private var islandCard: some View {
        VStack(alignment: .leading, spacing: 14) {
            HStack(spacing: 10) {
                NavigationLink(value: MobileRoute.showing) {
                    HStack(spacing: 5) {
                        Text(provider?.name ?? "Choose a service").font(.subheadline.weight(.semibold))
                        Image(systemName: "chevron.down").font(.caption2.weight(.bold))
                    }
                    .foregroundStyle(.white)
                    .padding(.horizontal, 12).padding(.vertical, 6)
                    .background(.white.opacity(0.12), in: Capsule())
                }
                .accessibilityIdentifier("dashboard-showing")
                Spacer(minLength: 8)
                if let focus = state.focus, focus.deviceCount > 0 {
                    if focus.deviceCount > 1 {
                        NavigationLink(value: MobileRoute.computers) {
                            Label(focus.deviceName, systemImage: focus.deviceSymbol)
                                .font(.caption).lineLimit(1)
                        }
                        .accessibilityLabel("Choose computer, showing \(focus.deviceName)")
                        .accessibilityIdentifier("dashboard-computer-picker")
                    } else {
                        Label(focus.deviceName, systemImage: focus.deviceSymbol)
                            .font(.caption).lineLimit(1)
                    }
                }
            }
            IslandDetails(state: state, stale: state.isStale())
        }
        .padding(18)
        .background(.black, in: RoundedRectangle(cornerRadius: 28, style: .continuous))
        .overlay(RoundedRectangle(cornerRadius: 28, style: .continuous).strokeBorder(.white.opacity(0.1)))
        .environment(\.colorScheme, .dark)
        // A picture of the Island, which has one size. The task and usage cards
        // below say the same things and follow the reader's text size.
        .dynamicTypeSize(...DynamicTypeSize.xxLarge)
    }

    private var islandButton: some View {
        Button { Task { await model.startActivity() } } label: {
            HStack(spacing: 10) {
                Image(systemName: "capsule.fill")
                Text("Show in Dynamic Island").multilineTextAlignment(.center)
            }
            .font(.subheadline.weight(.semibold))
            .frame(maxWidth: .infinity)
        }
        .buttonStyle(PrimaryCapsuleButtonStyle(height: 44))
        .disabled(model.busy)
    }

    // MARK: Tasks

    private func tasks(_ presentation: MobileDashboardPresentation) -> some View {
        let sessions = state.sessions
        let additional = state.additionalSessionCount
        return DashboardCard(title: "Tasks") {
            // Side by side while they fit, stacked once the text is large.
            ViewThatFits(in: .horizontal) {
                HStack(spacing: 8) {
                    CountChip(count: state.workingCount, label: "working", color: onlineGreen)
                    CountChip(count: state.waitingCount, label: "need you", color: .orange)
                }
                VStack(alignment: .leading, spacing: 8) {
                    CountChip(count: state.workingCount, label: "working", color: onlineGreen)
                    CountChip(count: state.waitingCount, label: "need you", color: .orange)
                }
            }
        } content: {
            if sessions.isEmpty {
                HStack(spacing: 12) {
                    Image(systemName: "moon.zzz.fill").font(.title3).foregroundStyle(.secondary)
                    VStack(alignment: .leading, spacing: 2) {
                        Text("Nothing running").font(.subheadline.weight(.semibold))
                        Text("Tasks you start on a computer show up here.").font(.footnote).foregroundStyle(.secondary)
                    }
                }
                .frame(maxWidth: .infinity, alignment: .leading)
                .padding(.vertical, 6)
            } else {
                VStack(spacing: 0) {
                    ForEach(sessions.indices, id: \.self) { index in
                        TaskRow(session: sessions[index], providerName: presentation.providerNames[index])
                        if index < sessions.count - 1 || additional > 0 {
                            Divider().padding(.leading, 30)
                        }
                    }
                    if additional > 0 {
                        Text("+\(additional) more")
                            .font(.footnote).foregroundStyle(.secondary)
                            .frame(maxWidth: .infinity, alignment: .leading)
                            .padding(.leading, 30).padding(.vertical, 10)
                    }
                }
            }
        }
    }
    // MARK: Usage

    /// Usage is independent of task activity. An unavailable reading needs an explanation, not an absent card.
    private func usageSummary(_ presentation: MobileDashboardPresentation) -> some View {
        Group {
            if let provider, presentation.showsUsage {
                usage(provider, presentation)
            } else {
                DashboardCard(title: provider.map { "Usage · \($0.name)" } ?? "Usage") {
                    EmptyView()
                } content: {
                    Text(IslandReading(state: state, stale: state.isStale()).quotaMessage ?? "No quota data from this computer yet.")
                        .font(.subheadline).foregroundStyle(.secondary)
                }
            }
        }
    }

    private func usage(_ provider: MobileProvider, _ presentation: MobileDashboardPresentation) -> some View {
        DashboardCard(title: "Usage · \(provider.name)") {
            EmptyView()
        } content: {
            VStack(spacing: 14) {
                if state.isStale() || provider.state == "stale" {
                    Label("Last reported usage · may be out of date", systemImage: "clock.arrow.circlepath")
                        .font(.footnote).foregroundStyle(.secondary)
                        .frame(maxWidth: .infinity, alignment: .leading)
                }
                ForEach(provider.windows.indices, id: \.self) { index in
                    UsageBar(window: provider.windows[index], drawsQuota: presentation.drawsQuota)
                }
                if let tokens = provider.todayTokens, presentation.showsTokens {
                    HStack {
                        Text("Today on \(state.focus?.deviceName ?? "this computer")").foregroundStyle(.secondary)
                        Spacer()
                        Text("\(tokens.formatted(.number.notation(.compactName))) tokens\(provider.localState == "partial" ? " · partial" : "")")
                            .fontWeight(.semibold).monospacedDigit()
                    }
                    .font(.subheadline)
                }
            }
        }
    }

    private var refreshSchedule: some TimelineSchedule {
        #if CODERIM_RUST_MOBILE_FROM_SOURCE
        RelayRefreshSchedule(anchor: .now, lastRefresh: model.lastRefresh)
        #else
        PeriodicTimelineSchedule(from: .now, by: 1)
        #endif
    }

    private var updated: some View {
        TimelineView(refreshSchedule) { context in
            Group {
                if let last = model.lastRefresh {
                    let seconds = max(0, Int(context.date.timeIntervalSince(last)))
                    Text(seconds < 5 ? "Relay checked just now" : "Relay checked \(seconds < 60 ? "\(seconds)s" : "\(seconds / 60)m") ago")
                } else {
                    Text("Checking…")
                }
            }
            .font(.caption).foregroundStyle(.tertiary).monospacedDigit()
            .frame(maxWidth: .infinity)
        }
    }
}

// MARK: - Pieces

private struct DashboardCard<Accessory: View, Content: View>: View {
    let title: String
    @ViewBuilder var accessory: Accessory
    @ViewBuilder var content: Content
    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            ViewThatFits(in: .horizontal) {
                HStack {
                    Text(title).font(.headline)
                    Spacer(minLength: 8)
                    accessory
                }
                VStack(alignment: .leading, spacing: 8) {
                    Text(title).font(.headline)
                    accessory
                }
            }
            content
        }
        .padding(16)
        .background(Color(.secondarySystemGroupedBackground), in: RoundedRectangle(cornerRadius: 22, style: .continuous))
    }
}

private struct CountChip: View {
    let count: Int
    let label: String
    let color: Color
    var body: some View {
        HStack(spacing: 5) {
            Circle().fill(count > 0 ? color : Color(.tertiaryLabel)).frame(width: 7, height: 7)
            // One piece: a chip that wraps inside its own capsule reads as broken.
            Text("\(count) \(label)").monospacedDigit().lineLimit(1).fixedSize(horizontal: true, vertical: false)
        }
        .font(.caption.weight(.medium))
        .foregroundStyle(count > 0 ? .primary : .secondary)
        .padding(.horizontal, 9).padding(.vertical, 5)
        .background(Color(.tertiarySystemFill), in: Capsule())
    }
}

private struct TaskRow: View {
    let session: MobileSession
    let providerName: String
    private var phase: (String, Color, String) {
        switch session.phase {
        case .working: ("Working", onlineGreen, "circle.dotted.circle.fill")
        case .waiting: ("Needs your input", .orange, "exclamationmark.bubble.fill")
        case .idle: ("Idle", .secondary, "pause.circle.fill")
        case .unavailable: ("Unavailable", .secondary, "exclamationmark.triangle.fill")
        }
    }
    private var detail: Text {
        var line = Text(phase.0).foregroundStyle(phase.1)
        if !session.title.isEmpty { line = line + Text(" · \(providerName)").foregroundStyle(.secondary) }
        if let since = session.since {
            line = line + Text(" · \(Date(timeIntervalSince1970: since), format: .relative(presentation: .numeric, unitsStyle: .abbreviated))")
                .foregroundStyle(.secondary)
        }
        return line
    }
    var body: some View {
        HStack(alignment: .top, spacing: 12) {
            Image(systemName: phase.2)
                .font(.body).foregroundStyle(phase.1)
                .symbolEffect(.pulse, isActive: session.phase == .working)
                .frame(width: 18)
            VStack(alignment: .leading, spacing: 3) {
                Text(session.title.isEmpty ? providerName : session.title)
                    .font(.subheadline.weight(.medium)).lineLimit(2)
                    .privacySensitive()
                // One run of text, so at large sizes it wraps instead of being cut off.
                detail.font(.caption).lineLimit(3)
            }
            Spacer(minLength: 0)
        }
        .padding(.vertical, 10)
        .accessibilityElement(children: .combine)
    }
}

private struct UsageBar: View {
    let window: MobileUsageWindow
    let drawsQuota: Bool
    private var remaining: Double? { drawsQuota ? window.remainingPercent : nil }
    var body: some View {
        VStack(alignment: .leading, spacing: 6) {
            HStack(alignment: .firstTextBaseline) {
                Text(window.name).font(.subheadline)
                Spacer()
                Text(remaining.map { "\(Int($0.rounded()))% left" } ?? "—")
                    .font(.subheadline.weight(.semibold)).monospacedDigit()
            }
            GeometryReader { geometry in
                ZStack(alignment: .leading) {
                    Capsule().fill(Color(.tertiarySystemFill))
                    if let remaining, remaining > 0 {
                        Capsule().fill(IslandReading.color(for: remaining).gradient)
                            .frame(width: geometry.size.width * remaining / 100)
                    }
                }
            }
            .frame(height: 8)
            if let resets = window.resetsAt, resets > Date().timeIntervalSince1970 {
                Text("Resets \(Date(timeIntervalSince1970: resets), format: .relative(presentation: .named))")
                    .font(.caption).foregroundStyle(.secondary)
            }
        }
        .accessibilityElement(children: .combine)
    }
}
