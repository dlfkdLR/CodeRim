import ActivityKit
import AppIntents
import Foundation

struct IslandNavigationIntent: LiveActivityIntent {
    static let title: LocalizedStringResource = "Change CodeRim view"
    static let openAppWhenRun = false
    static let isDiscoverable = false

    @Parameter(title: "Connection") var connectionID: String
    @Parameter(title: "Selection") var selection: String

    init() {}
    init(connectionID: String, selection: String) {
        self.connectionID = connectionID
        self.selection = selection
    }

    func perform() async throws -> some IntentResult {
        let binding = connectionID
        let activities = Live.activities.filter { $0.canUpdate(binding) }
        guard !activities.isEmpty else { return .result() }
        let command = try JSONDecoder().decode(Wire.self, from: Data(selection.utf8))
        var store: any ConnectionStore = DeviceVault.shared
        var transport: any HTTPTransport = HTTPS.shared
        #if DEBUG && targetEnvironment(simulator)
        if Fixture.enabled {
            store = Fixture.shared
            transport = Fixture.shared
        }
        #endif
        guard let saved = try await store.load() else { return .result() }
        let call = try Client.prepare(command, stored: saved, connectionID: binding)
        let response = await transport.send(call)
        // A sign-out or origin change while the request was running invalidates it.
        guard try await store.load() == saved else { return .result() }
        for activity in activities where activity.canUpdate(binding) {
            let result = try Client.receive(command, reply: response, previous: activity.content.state)
            if result.accepted, let state = result.state { await activity.update(try Client.content(state)) }
        }
        return .result()
    }
}

extension Activity where Attributes == CodeRimActivityAttributes {
    func canUpdate(_ connectionID: String) -> Bool {
        attributes.connectionID == connectionID && (activityState == .active || activityState == .stale)
    }
}
