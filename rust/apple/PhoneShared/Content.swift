import ActivityKit
import CodeRimApple
import Foundation

/// ActivityKit needs a Codable, Hashable content state with the v1 fields at
/// the top level. Keep the wire shape intact. Only Rust interprets the DTO.
enum Wire: Codable, Hashable, Sendable, ExpressibleByDictionaryLiteral, ExpressibleByStringLiteral {
    case object([String: Wire])
    case array([Wire])
    case string(String)
    case number(Double)
    case integer(Int64)
    case bool(Bool)
    case null

    init(dictionaryLiteral elements: (String, Wire)...) { self = .object(Dictionary(uniqueKeysWithValues: elements)) }
    init(stringLiteral value: String) { self = .string(value) }
    init(from decoder: Decoder) throws {
        let value = try decoder.singleValueContainer()
        if value.decodeNil() { self = .null }
        else if let b = try? value.decode(Bool.self) { self = .bool(b) }
        else if let n = try? value.decode(Int64.self) { self = .integer(n) }
        else if let n = try? value.decode(Double.self) { self = .number(n) }
        else if let text = try? value.decode(String.self) { self = .string(text) }
        else if let values = try? value.decode([Wire].self) { self = .array(values) }
        else { self = .object(try value.decode([String: Wire].self)) }
    }

    func encode(to encoder: Encoder) throws {
        var value = encoder.singleValueContainer()
        switch self {
        case let .object(v): try value.encode(v)
        case let .array(v): try value.encode(v)
        case let .string(v): try value.encode(v)
        case let .number(v): try value.encode(v)
        case let .integer(v): try value.encode(v)
        case let .bool(v): try value.encode(v)
        case .null: try value.encodeNil()
        }
    }
}

struct CodeRimActivityAttributes: ActivityAttributes {
    typealias ContentState = Wire
    var connectionID: String
    var displayName = "CodeRim"
}

typealias Live = Activity<CodeRimActivityAttributes>

struct Card: Decodable, Sendable {
    struct Reading: Decodable, Sendable {
        let name, value: String
        let fraction, resetsAt: Double?
    }
    struct Session: Decodable, Sendable, Identifiable {
        let id: Int
        let phase, title: String
        let since: Double?
    }
    struct Control: Decodable, Sendable, Identifiable {
        var id: String { command }
        let name, spoken, command: String
        let icon, provider, phase: String?
        let selected, pinned: Bool?
    }
    struct Controls: Decodable, Sendable {
        let picker, device: Control?
        let open: Bool
        let choices, actions: [Control]
        let caption: String
    }
    let provider, providerID, device, symbol: String
    let position: String?
    let remaining, today, todaySpoken, phase, tone: String
    let fraction: Double?
    let windows: [Reading]
    let offline: Bool
    let sessions: [Session]
    let extra: Int
    let staleAt, updatedAt: Double
    let notice: String?
    let controls: Controls?
}

enum Client {
    static var korean: Bool { Locale.preferredLanguages.first?.hasPrefix("ko") == true }
    static func direct<Result: Decodable>(_ input: Wire, body: Data = Data(), as type: Result.Type) throws -> Result {
        try AppleBridge.sync(UInt32(CODERIM_LIVE_ACTIVITY), input, body: body, as: type)
    }

    static func card(_ state: Wire, stale: Bool = false, now: Date = Date()) throws -> Card {
        try direct(["action": "card", "now": .number(now.timeIntervalSince1970),
                    "korean": .bool(korean), "stale": .bool(stale)],
                   body: JSONEncoder().encode(state), as: Card.self)
    }

    static func valid(_ payload: String) -> Bool {
        struct Validation: Decodable { let valid: Bool }
        return (try? direct(["action": "validate", "payload": .string(payload)], as: Validation.self).valid) == true
    }

    static func content(_ state: Wire) throws -> ActivityContent<Wire> {
        let model = try card(state)
        return ActivityContent(state: state, staleDate: Date(timeIntervalSince1970: model.staleAt))
    }
}
