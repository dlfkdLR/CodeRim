import Foundation
#if CODERIM_RUST_MOBILE_FROM_SOURCE
import CCodeRimMobile
import os
#endif

public enum MobileRelayError: LocalizedError, Sendable {
    case invalidServer, invalidResponse, rejected(Int), tooLarge, keychain, expired
    public var errorDescription: String? {
        switch self {
        case .invalidServer: "Check the relay server’s HTTPS address."
        case .invalidResponse: "The server response could not be read."
        case .rejected(401), .expired: "This connection or QR code has expired. Connect again."
        case .rejected(503): "The CodeRim relay is busy today, so new connections are paused until 00:00 UTC."
        case .rejected(403): "This request is not allowed on this device."
        case .rejected(429): "Too many requests. Try again shortly."
        case .rejected: "The relay server could not process the request."
        case .tooLarge: "The data exceeds the allowed size."
        case .keychain: "Could not save the connection details to Keychain."
        }
    }
}

#if CODERIM_RUST_MOBILE_FROM_SOURCE
/// Reuse an already decoded foreground response only after the new network body
/// proves that the relay evaluation time is its sole change.
private final class MobileSnapshotReads: @unchecked Sendable {
    private typealias Entry = (bytes: Data, value: MobileSnapshotResponse, clock: cr_mobile_catalog_span)
    private let lock = NSLock()
    private var previous: Entry?

    func read(_ data: Data) throws -> MobileSnapshotResponse {
        guard (512...32_768).contains(data.count) else {
            lock.withLock { previous = nil }
            return try Self.decode(data)
        }
        let old = lock.withLock { previous }
        if let old {
            let seconds = old.bytes.withUnsafeBytes { before in
                data.withUnsafeBytes { after in
                    cr_mobile_refresh_clock(before.bindMemory(to: UInt8.self).baseAddress, before.count, old.clock,
                                            after.bindMemory(to: UInt8.self).baseAddress, after.count)
                }
            }
            if seconds.isFinite {
                var updated = old.value
                updated.state.evaluatedAt = seconds
                return updated
            }
        }
        let result = try Self.decode(data)
        let clock = data.withUnsafeBytes { raw in
            cr_mobile_refresh_clock_span(raw.bindMemory(to: UInt8.self).baseAddress, raw.count,
                                         result.state.evaluatedAt ?? .nan)
        }
        lock.withLock { previous = clock.end > 0 ? (data, result, clock) : nil }
        return result
    }

    private static func decode(_ data: Data) throws -> MobileSnapshotResponse {
        if data.count >= 2048 { return try MobileRelayClient.decodeSnapshot(data) }
        return try JSONDecoder().decode(MobileSnapshotResponse.self, from: data)
    }
}
#endif

/// Authentication never follows a redirect, including redirects to another HTTPS origin.
private class MobileNoRedirect: NSObject, URLSessionTaskDelegate, @unchecked Sendable {
    func urlSession(_ session: URLSession, task: URLSessionTask,
                    willPerformHTTPRedirection response: HTTPURLResponse, newRequest request: URLRequest,
                    completionHandler: @escaping @Sendable (URLRequest?) -> Void) {
        completionHandler(nil)
    }
}

#if CODERIM_RUST_MOBILE_FROM_SOURCE
/// URLSession owns the network task, while Rust owns the response bytes until JSONDecoder reads them.
private final class MobileRelayResponseTask: MobileNoRedirect, URLSessionDataDelegate, @unchecked Sendable {
    private final class Body: @unchecked Sendable {
        // Every access is serialized by the task's state lock.
        let handle = cr_mobile_snapshot_body_new()
        deinit { cr_mobile_snapshot_body_drop(handle) }

        func take() -> Data {
            let bytes = cr_mobile_snapshot_body_take(handle)
            guard let data = bytes.data else { return Data() }
            let capacity = bytes.capacity
            return Data(bytesNoCopy: data, count: bytes.length, deallocator: .custom { pointer, _ in
                cr_mobile_snapshot_bytes_free(pointer.assumingMemoryBound(to: UInt8.self), capacity)
            })
        }
    }

    private struct State {
        let body = Body()
        var task: URLSessionDataTask?
        var continuation: CheckedContinuation<Data, Error>?
        var cancelled = false
    }
    private let state = OSAllocatedUnfairLock(initialState: State())

    static func read(_ request: URLRequest, on session: URLSession) async throws -> Data {
        let reader = MobileRelayResponseTask()
        return try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let task = session.dataTask(with: request)
                task.delegate = reader
                let cancelled = reader.state.withLock { value in
                    value.task = task
                    value.continuation = continuation
                    return value.cancelled
                }
                if cancelled { task.cancel() }
                task.resume()
            }
        } onCancel: {
            let task = reader.state.withLock { value in
                value.cancelled = true
                return value.task
            }
            task?.cancel()
        }
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask,
                    didReceive response: URLResponse) async -> URLSession.ResponseDisposition {
        let status = (response as? HTTPURLResponse)?.statusCode
        let outcome = state.withLock { value in
            cr_mobile_snapshot_body_header(value.body.handle, status != nil, Int64(status ?? 0))
        }
        switch Int(outcome) {
        case CR_SNAPSHOT_OK: return .allow
        case CR_SNAPSHOT_REJECTED: finish(error: MobileRelayError.rejected(status ?? 0))
        default: finish(error: MobileRelayError.invalidResponse)
        }
        return .cancel
    }

    func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        let outcome = state.withLock { value in
            data.withUnsafeBytes { bytes in
                cr_mobile_snapshot_body_append(value.body.handle, bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
            }
        }
        if Int(outcome) != CR_SNAPSHOT_OK {
            finish(error: Int(outcome) == CR_SNAPSHOT_TOO_LARGE ? MobileRelayError.tooLarge : .invalidResponse)
            dataTask.cancel()
        }
    }

    func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: Error?) {
        finish(error: error)
    }

    private func finish(error: Error?) {
        let completion = state.withLock { value -> (CheckedContinuation<Data, Error>, Result<Data, Error>)? in
            guard let continuation = value.continuation else { return nil }
            value.continuation = nil
            value.task = nil
            if let error { return (continuation, .failure(error)) }
            return (continuation, .success(value.body.take()))
        }
        if let (continuation, result) = completion { continuation.resume(with: result) }
    }
}
#endif

public protocol MobileRelayServing: Sendable {
    var endpoint: URL { get }
    func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(
        _ method: String, _ path: String, token: String?, body: Body
    ) async throws -> Response
    func get<Response: Decodable & Sendable>(_ path: String, token: String) async throws -> Response
}

public final class MobileRelayClient: MobileRelayServing, Sendable {
    #if CODERIM_RUST_MOBILE_FROM_SOURCE
    private let snapshotReads = MobileSnapshotReads()
    #endif
    public let endpoint: URL
    // LiveActivityIntent creates a client for each tap. Reuse the app's ordinary connection so
    // opening a picker does not pay for a new DNS/TLS connection on every action.
    private static let sharedSession = URLSession(configuration: configuration(pairingPoll: false))
    private let session: URLSession
    private let pairingSession: URLSession
    #if !CODERIM_RUST_MOBILE_FROM_SOURCE
    private let redirectDelegate = MobileNoRedirect()
    #endif

    public static func validatedEndpoint(_ text: String) throws -> URL {
        guard let c = URLComponents(string: text.trimmingCharacters(in: .whitespacesAndNewlines)),
              c.scheme == "https", let host = c.host, !host.isEmpty,
              c.user == nil, c.password == nil, c.query == nil, c.fragment == nil,
              c.path.isEmpty || c.path == "/" else { throw MobileRelayError.invalidServer }
        // One spelling per origin: `https://Relay.example.com:443/` and `https://relay.example.com` are the same
        // server, so a QR code from a Mac and one from a Windows PC never look like a change of server.
        var origin = URLComponents()
        origin.scheme = "https"; origin.host = host.lowercased(); origin.port = c.port == 443 ? nil : c.port
        guard let url = origin.url else { throw MobileRelayError.invalidServer }
        return url
    }
    /// Whether two addresses name the same relay, including addresses saved before they were normalized.
    public static func sameOrigin(_ a: URL, _ b: URL) -> Bool {
        guard let a = try? validatedEndpoint(a.absoluteString), let b = try? validatedEndpoint(b.absoluteString) else { return a == b }
        return a == b
    }
    public convenience init(endpoint: URL) throws {
        try self.init(endpoint: endpoint, protocolClasses: nil)
    }
    init(endpoint: URL, protocolClasses: [AnyClass]?) throws {
        self.endpoint = try Self.validatedEndpoint(endpoint.absoluteString)
        let ordinary = Self.configuration(pairingPoll: false)
        let pairing = Self.configuration(pairingPoll: true)
        if let protocolClasses { ordinary.protocolClasses = protocolClasses; pairing.protocolClasses = protocolClasses }
        session = protocolClasses == nil ? Self.sharedSession : URLSession(configuration: ordinary)
        pairingSession = URLSession(configuration: pairing)
    }
    static func configuration(pairingPoll: Bool) -> URLSessionConfiguration {
        let configuration = URLSessionConfiguration.ephemeral
        // The relay waits 20 seconds before returning an empty pairing poll.
        configuration.timeoutIntervalForRequest = pairingPoll ? 30 : 15
        configuration.timeoutIntervalForResource = pairingPoll ? 35 : 20
        configuration.httpCookieStorage = nil
        configuration.urlCache = nil
        return configuration
    }
    public func send<Response: Decodable & Sendable, Body: Encodable & Sendable>(
        _ method: String, _ path: String, token: String? = nil, body: Body
    ) async throws -> Response {
        let data = try Self.commandData(body)
        return try await request(method, path, token: token, body: data)
    }

    static func commandData<Body: Encodable>(_ body: Body) throws -> Data {
        #if CODERIM_RUST_MOBILE_FROM_SOURCE
        if Body.self == MobilePreferences.self, let preferences = body as? MobilePreferences {
            let ids = preferences.providerIDs
            // The relay accepts up to 100 IDs of 48 bytes each. Small writes need
            // no scratch buffer. Nonstandard restored values keep Codable's spelling.
            if (8...100).contains(ids.count),
               let first = ids.first, first.utf8.allSatisfy({ $0 < 128 }),
               ids.allSatisfy({ $0.utf8.count <= 48 }) {
                var joined = ids.joined(separator: ",")
                let data: Data? = joined.withUTF8 { text in
                    var output = Data(count: 18 + text.count + 2 * ids.count)
                    let count = output.withUnsafeMutableBytes { bytes in
                        cr_mobile_preferences_json(text.baseAddress, text.count, ids.count,
                                                   bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count)
                    }
                    guard count > 0 else { return nil }
                    output.count = count
                    return output
                }
                if let data { return data }
            }
        }
        #endif
        let data = try JSONEncoder().encode(body)
        guard data.count <= 262_144 else { throw MobileRelayError.tooLarge }
        return data
    }
    public func get<Response: Decodable & Sendable>(_ path: String, token: String) async throws -> Response {
        try await request("GET", path, token: token, body: nil)
    }
    private func request<Response: Decodable & Sendable>(_ method: String, _ path: String, token: String?, body: Data?) async throws -> Response {
        guard path.hasPrefix("/v1/"), !path.contains("?"), !path.contains("..") else { throw MobileRelayError.invalidServer }
        var request = URLRequest(url: endpoint.appendingPathComponent(String(path.dropFirst())))
        let pairingPoll = method == "POST" && path == "/v1/pairing/poll"
        let session = pairingPoll ? pairingSession : session
        request.timeoutInterval = pairingPoll ? 30 : 15
        request.httpMethod = method; request.httpBody = body
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        // Old relays ignore the header. A newer relay binds each listed device to
        // its pairing and asks for a fresh selection when an old list lacks it.
        if (method == "GET" && path == "/v1/snapshot") || (method == "POST" && path == "/v1/view")
            || (method == "DELETE" && path.hasPrefix("/v1/devices/")) {
            request.setValue("1", forHTTPHeaderField: "CodeRim-Device-Selection")
        }
        if let token { request.setValue("Bearer \(token)", forHTTPHeaderField: "Authorization") }
        #if CODERIM_RUST_MOBILE_FROM_SOURCE
        let data = try await MobileRelayResponseTask.read(request, on: session)
        #else
        let data = try await responseData(request, on: session)
        #endif
        do {
            #if CODERIM_RUST_MOBILE_FROM_SOURCE
            if Response.self == MobileSnapshotResponse.self {
                return try snapshotReads.read(data) as! Response
            }
            #endif
            return try JSONDecoder().decode(Response.self, from: data)
        } catch { throw MobileRelayError.invalidResponse }
    }

    #if CODERIM_RUST_MOBILE_FROM_SOURCE
    /// Decode compact catalogs from the relay's UTF-8 bytes. JSONDecoder reads the same
    /// envelope with the two catalogs emptied, retaining its handling of all other fields.
    static func decodeSnapshot(_ data: Data) throws -> MobileSnapshotResponse {
        let decoder = JSONDecoder()
        return try data.withUnsafeBytes { raw in
            let bytes = raw.bindMemory(to: UInt8.self)
            let plan = cr_mobile_catalog_plan(bytes.baseAddress, bytes.count)
            guard let rows = plan.providers, let start = bytes.baseAddress else {
                return try decoder.decode(MobileSnapshotResponse.self, from: data)
            }
            defer { cr_mobile_catalog_free(plan) }
            let available = plan.available.content, display = plan.display.content
            let ranges = available.start <= display.start ? [available, display] : [display, available]
            let omitted = Int((available.end - available.start) + (display.end - display.start))
            var envelope = Data(capacity: bytes.count - omitted)
            var cursor = 0
            for span in ranges where span.start > 0 {
                envelope.append(start + cursor, count: Int(span.start) - cursor)
                cursor = Int(span.end)
            }
            envelope.append(start + cursor, count: bytes.count - cursor)
            var result = try decoder.decode(MobileSnapshotResponse.self, from: envelope)
            func text(_ span: cr_mobile_catalog_span) -> String {
                String(decoding: bytes[Int(span.start)..<Int(span.end)], as: UTF8.self)
            }
            func providers(_ catalog: cr_mobile_catalog_range) -> [MobileProviderOption] {
                let first = Int(catalog.first)
                return (first..<(first + Int(catalog.count))).map { index in
                    let row = rows[index]
                    return MobileProviderOption(id: text(row.id), name: text(row.name))
                }
            }
            result.availableProviders = providers(plan.available)
            if display.start > 0 { result.displayProviders = providers(plan.display) }
            return result
        }
    }
    #endif

    #if !CODERIM_RUST_MOBILE_FROM_SOURCE
    private func responseData(_ request: URLRequest, on session: URLSession) async throws -> Data {
        let (bytes, response) = try await session.bytes(for: request, delegate: redirectDelegate)
        guard let http = response as? HTTPURLResponse else { throw MobileRelayError.invalidResponse }
        guard http.statusCode == 200 else { throw MobileRelayError.rejected(http.statusCode) }
        var data = Data()
        for try await byte in bytes {
            guard data.count < 524_288 else { throw MobileRelayError.tooLarge }
            data.append(byte)
        }
        return data
    }
    #endif
}
