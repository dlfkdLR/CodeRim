import Foundation

// Executes the previous desktop projection and mobile v1 Codable types
// against stdin. Never opens a network client or application database.
@main
struct Legacy {
    static func main() throws {
        let bytes = FileHandle.standardInput.readDataToEndOfFile()
        let decoder = JSONDecoder()
        let encoder = JSONEncoder()
        func read<T: Decodable>(_ type: T.Type) throws -> T { try decoder.decode(type, from: bytes) }
        func send<T: Encodable>(_ value: T) throws { FileHandle.standardOutput.write(try encoder.encode(value)) }
        switch CommandLine.arguments[1] {
        case "snapshot", "shared":
            decoder.dateDecodingStrategy = .iso8601
            var source = try read(CompanionSnapshot.self)
            // The publisher writes TimeZone.current.identifier. Foundation
            // canonicalizes UTC to GMT while the M0 fixture uses UTC.
            guard TimeZone.current.secondsFromGMT() == 0 else { throw MobileRelayError.invalidServer }
            for index in source.providers.indices where source.providers[index].localUsage?.timeZoneIdentifier == "UTC" {
                source.providers[index].localUsage?.timeZoneIdentifier = TimeZone.current.identifier
            }
            let now = Date(timeIntervalSince1970: 1768478400)
            let session = AgentSession(id: "fixture", name: "Synthetic", detail: "Synthetic task",
                                       state: .busy, waitingFor: nil, since: now.addingTimeInterval(-20))
            try send(LegacyProjection.snapshot(source, sessions: ["codex": [session]],
                shareTitles: CommandLine.arguments[1] == "shared", now: now))
        case "label":
            try send(MobileDesktopLabel(platform: "macOS", name: "Fixture"))
        case "offer":
            let offer = try read(MobilePairingStart.self)
            try send(MobilePairingLink(relay: URL(string: "https://relay.test")!,
                id: offer.id, secret: offer.secret).qrPayload)
        case "scan":
            guard let qr = MobilePairingLink(try read(String.self)),
                  qr.relay.absoluteString == "https://relay.test" else { throw MobileRelayError.invalidServer }
            try send(MobilePairingRequest(id: qr.id, secret: qr.secret))
        case "poll": try send(read(MobilePairingPoll.self))
        case "account": try send(read(MobileSessionToken.self))
        case "claimed": try send(read(MobileClaimResult.self))
        case "response": try send(read(MobileSnapshotResponse.self))
        case "navigation": try send(read(MobileNavigation.self))
        case "preferences": try send(read(MobilePreferences.self))
        case "reply":
            let ack = try read(MobileSnapshotReply.self)
            guard ack.ok && ack.interval == 300 else { throw MobileRelayError.invalidResponse }
            try send(ack.ok)
        default: throw MobileRelayError.invalidResponse
        }
    }
}
