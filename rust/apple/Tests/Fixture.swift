#if DEBUG && targetEnvironment(simulator)
import Foundation

/// Simulator-only HTTP and vault doubles. This class has no network service,
/// persistence or reference to the production endpoint.
actor Fixture: ConnectionStore, HTTPTransport {
    static let shared = Fixture()
    static let enabled = ProcessInfo.processInfo.arguments.contains("--ui-fixture")
        || ProcessInfo.processInfo.environment["XCTestConfigurationFilePath"] != nil
    // ActivityKit outlives a terminated XCTest host. Each synthetic launch
    // needs its own connection so an earlier activity cannot win the revision
    // check of a completely different test's relay.
    static let token = "fixture-only-" + UUID().uuidString.lowercased()
    static let saved = #"{"endpoint":"https://fixture.invalid","token":"\#(token)","expiresAt":1}"#
    private var stored: String? = ProcessInfo.processInfo.arguments.contains("--ui-connected") ? saved : nil
    private var computer = "computer-1"
    private var provider = "codex"
    private var revision = 3
    private var removed = Set<String>()
    private var selected: [String] = []
    private var picker = false
    private let reference = Date().timeIntervalSince1970
    private var failRemoval = ProcessInfo.processInfo.arguments.contains("--ui-retry-removal")
    private enum Failure: Error { case locked }
    func load() -> String? { stored }
    func replace(_ stored: String?) throws {
        if stored == nil, failRemoval { failRemoval = false; throw Failure.locked }
        self.stored = stored
    }

    private func reply(_ value: Any) -> HTTPReply {
        guard let data = try? JSONSerialization.data(withJSONObject: value) else { return .offline }
        return HTTPReply(status: 200, data: data)
    }

    func send(_ call: HTTPCall) -> HTTPReply {
        guard call.url.hasPrefix("https://fixture.invalid/v1/") else { return .offline }
        let path = String(call.url.dropFirst("https://fixture.invalid/v1/".count))
        if path == "accounts" { return reply(["token": Self.token, "expiresAt": reference + 86400]) }
        guard call.bearer == Self.token else { return HTTPReply(status: 401) }
        let body = (try? JSONSerialization.jsonObject(with: Data((call.body ?? "{}").utf8))) as? [String: Any] ?? [:]
        switch path {
        case "pairing/claim":
            return reply(["deviceID": "computer-1", "name": "Studio", "platform": "macOS"])
        case "preferences":
            selected = body["providerIDs"] as? [String] ?? []
            if !selected.isEmpty && !selected.contains(provider) { provider = selected[0] }
            revision += 1
        case "view":
            if (body["expectedRevision"] as? Int) == revision {
                let axis = body["axis"] as? String
                if axis == "provider-picker" { picker.toggle() }
                if axis == "device-select", let target = body["deviceID"] as? String { computer = target }
                if axis == "device" { computer = computer == "computer-1" ? "computer-2" : "computer-1" }
                if axis == "provider", let target = body["providerID"] as? String { provider = target; picker = false }
                revision += 1
            }
            return answer()
        case "snapshot": return answer()
        case let path where path.hasPrefix("devices/"):
            let id = String(path.dropFirst("devices/".count))
            removed.insert(id)
            if computer == id { computer = id == "computer-1" ? "computer-2" : "computer-1" }
            revision += 1
        default: break
        }
        return reply(["ok": true])
    }

    private func answer() -> HTTPReply {
        typealias Object = [String: Any]
        guard let url = Bundle.main.url(forResource: "phone", withExtension: "json"),
              let data = try? Data(contentsOf: url),
              var result = try? JSONSerialization.jsonObject(with: data) as? Object,
              var state = result["state"] as? Object,
              let devices = result["devices"] as? [Object],
              var services = result["availableProviders"] as? [Object],
              var item = (state["providers"] as? [Object])?.first else { return .offline }
        if ProcessInfo.processInfo.arguments.contains("--ui-many-providers") {
            for index in 3...100 {
                services.append(["id": "service-\(index)", "name": "Service \(index)"])
            }
        }
        if ProcessInfo.processInfo.arguments.contains("--ui-no-providers") {
            services.removeAll()
        }
        let online = computer == "computer-1"
        let now = Date().timeIntervalSince1970
        let visible = devices.filter { !removed.contains($0["id"] as? String ?? "") }
        let filtered = services.filter { selected.isEmpty || selected.contains($0["id"] as? String ?? "") }
        let display = visible.firstIndex { $0["id"] as? String == computer }
        let index = filtered.firstIndex { $0["id"] as? String == provider }
        result["preferences"] = ["providerIDs": selected]
        result["devices"] = visible
        result["availableProviders"] = services
        result["displayProviders"] = filtered
        state["focus"] = ["deviceID": computer, "deviceName": online ? "Studio" : "Office",
                          "platform": online ? "macOS" : "windows", "deviceIndex": (display ?? -1) + 1,
                          "deviceCount": visible.count, "providerIndex": (index ?? -1) + 1, "providerCount": filtered.count]
        state["connection"] = online ? "connected" : "offline"
        state["updatedAt"] = reference
        state["evaluatedAt"] = now
        state["staleAt"] = reference + (online ? 660 : -400)
        state["viewRevision"] = revision
        state["providerPicker"] = ["isOpen": picker, "page": 0, "pageCount": 1, "mode": "quick",
                                   "options": Array(filtered.prefix(3)), "canPinCurrent": true]
        item["id"] = provider
        item["name"] = filtered.first { $0["id"] as? String == provider }?["name"] ?? "Unknown"
        item["updatedAt"] = reference
        item["todayTokens"] = provider == "codex" ? 125300 : 41030
        item["windows"] = [
            ["name": "5 hours", "remainingPercent": provider == "codex" ? 73 : 51, "resetsAt": reference + 8500],
            ["name": "Weekly", "remainingPercent": provider == "codex" ? 82 : 91, "resetsAt": reference + 495000]
        ]
        state["providers"] = filtered.isEmpty ? [] : [item]
        let automatic = ProcessInfo.processInfo.arguments.contains("--ui-automatic")
        state["workingCount"] = automatic ? 1 : 0
        state["sessions"] = [["providerID": provider, "phase": automatic ? "working" : "idle",
                              "title": "", "since": reference - 62] as Object]
        if filtered.isEmpty { state["sessions"] = [] }
        result["state"] = state
        return reply(result)
    }
}
#endif
