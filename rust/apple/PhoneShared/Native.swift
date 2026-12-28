import Foundation
import Security

struct HTTPCall: Decodable, Sendable {
    let method, url: String
    let bearer, body: String?
    let timeout: Double
}

struct HTTPReply: Sendable {
    let status: Int
    var data = Data()
    static let offline = HTTPReply(status: 0)
}

protocol HTTPTransport: Sendable {
    func send(_ call: HTTPCall) async -> HTTPReply
}

private final class NoRedirect: NSObject, URLSessionTaskDelegate, Sendable {
    func urlSession(_ session: URLSession, task: URLSessionTask, willPerformHTTPRedirection response: HTTPURLResponse,
                    newRequest request: URLRequest, completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

/// The Rust controller supplies the origin-bound URL, method, bearer and JSON.
/// The adapter has no API for following arbitrary links or changing origins.
final class HTTPS: HTTPTransport, Sendable {
    static let shared = HTTPS()
    private let session: URLSession
    private let redirects = NoRedirect()
    init() {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = 15
        configuration.timeoutIntervalForResource = 20
        configuration.httpShouldSetCookies = false
        configuration.httpCookieStorage = nil
        configuration.urlCredentialStorage = nil
        configuration.urlCache = nil
        self.session = URLSession(configuration: configuration)
    }
    func send(_ call: HTTPCall) async -> HTTPReply {
        guard let url = URL(string: call.url), url.scheme == "https", url.host != nil,
              url.path.hasPrefix("/v1/"), url.query == nil, url.fragment == nil, url.user == nil,
              url.password == nil, (call.body?.utf8.count ?? 0) <= 262_144 else { return .offline }
        var request = URLRequest(url: url)
        request.timeoutInterval = call.timeout
        request.httpMethod = call.method
        request.httpBody = call.body.map { Data($0.utf8) }
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        if let bearer = call.bearer { request.setValue("Bearer \(bearer)", forHTTPHeaderField: "Authorization") }
        do {
            let (stream, response) = try await session.bytes(for: request, delegate: redirects)
            defer { stream.task.cancel() }
            guard let http = response as? HTTPURLResponse else { return .offline }
            guard let limit = Self.bodyLimit(status: http.statusCode, path: url.path) else {
                return HTTPReply(status: http.statusCode)
            }
            guard http.expectedContentLength <= limit else { return HTTPReply(status: 413) }
            var data = Data()
            for try await byte in stream {
                guard data.count < limit else { return HTTPReply(status: 413) }
                data.append(byte)
            }
            return HTTPReply(status: http.statusCode, data: data)
        } catch {
            return .offline
        }
    }

    /// The v1 pairing endpoint uses 401 for both an expired offer and an
    /// expired account. Only that endpoint needs to forward its error code.
    static func bodyLimit(status: Int, path: String) -> Int? {
        if status == 200 { return 524_288 }
        return status == 401 && path == "/v1/pairing/claim" ? 1_024 : nil
    }
}

protocol ConnectionStore: Sendable {
    func load() async throws -> String?
    func replace(_ stored: String?) async throws
}

actor DeviceVault: ConnectionStore {
    static let shared = DeviceVault(account: "phone-v1")
    static let activity = DeviceVault(account: "phone-activity-v1")
    private let account: String
    private init(account: String) { self.account = account }
    enum Failure: Error { case unavailable }
    private var identity: [String: Any] {
        [kSecClass as String: kSecClassGenericPassword,
         kSecAttrService as String: "dev.coderim.CodeRim.RustPreview.Mobile.connection",
         kSecAttrAccount as String: account]
    }

    func load() throws -> String? {
        var query = identity
        query[kSecReturnData as String] = true
        query[kSecMatchLimit as String] = kSecMatchLimitOne
        var item: CFTypeRef?
        let code = SecItemCopyMatching(query as CFDictionary, &item)
        if code == errSecItemNotFound { return nil }
        guard code == errSecSuccess, let data = item as? Data, data.count <= 4096,
              let value = String(data: data, encoding: .utf8) else { throw Failure.unavailable }
        return value
    }

    func replace(_ stored: String?) throws {
        guard let stored else {
            let code = SecItemDelete(identity as CFDictionary)
            guard code == errSecSuccess || code == errSecItemNotFound else { throw Failure.unavailable }
            return
        }
        let attributes: [String: Any] = [
            kSecValueData as String: Data(stored.utf8),
            kSecAttrAccessible as String: kSecAttrAccessibleAfterFirstUnlockThisDeviceOnly,
        ]
        var code = SecItemUpdate(identity as CFDictionary, attributes as CFDictionary)
        if code == errSecItemNotFound {
            code = SecItemAdd(identity.merging(attributes) { _, new in new } as CFDictionary, nil)
        }
        guard code == errSecSuccess else { throw Failure.unavailable }
    }
}

extension Client {
    struct Received: Decodable, Sendable {
        let accepted: Bool
        let state: Wire?
        let retryAfter: Int?
    }

    static func prepare(_ command: Wire, stored: String, connectionID: String) throws -> HTTPCall {
        try direct(["action": "prepare", "stored": .string(stored), "connectionID": .string(connectionID),
                    "command": command], as: HTTPCall.self)
    }

    static func receive(_ command: Wire, reply: HTTPReply, previous: Wire? = nil, attempt: Int = 0) throws -> Received {
        try direct(["action": "receive", "command": command, "status": .integer(Int64(reply.status)),
                    "attempt": .integer(Int64(attempt)), "previous": previous ?? .null], body: reply.data, as: Received.self)
    }
}
