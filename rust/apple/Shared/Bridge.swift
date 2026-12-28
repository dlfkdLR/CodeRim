import CodeRimApple
import Foundation

/// Each call owns one Rust handle. Copy the bytes before releasing it, even
/// when the decoder or task is cancelled. No Rust pointer escapes this scope.
enum AppleBridge {
    enum Failure: Error, Equatable {
        case incompatible
        case capacity
        case operation(Int32)
        case invalidResponse
    }

    private static func invoke<Input: Encodable, Output: Decodable>(
        _ operation: UInt32, _ request: Input, handle: UInt64, body: Data, as type: Output.Type
    ) throws -> Output {
        let encoded = try JSONEncoder().encode(request)
        let result = encoded.withUnsafeBytes { options in
            body.withUnsafeBytes { payload in
                coderim_apple_v1_call(
                    handle, operation, options.bindMemory(to: UInt8.self).baseAddress, options.count,
                    payload.bindMemory(to: UInt8.self).baseAddress, payload.count
                )
            }
        }
        guard result.status == CODERIM_OK else {
            if result.status == CODERIM_CANCELLED { throw CancellationError() }
            throw Failure.operation(result.status)
        }
        guard let bytes = result.data, result.len > 0, result.len <= 1_048_576 else {
            throw Failure.invalidResponse
        }
        return try JSONDecoder().decode(type, from: Data(bytes: bytes, count: result.len))
    }

    /// Mutating phone transitions and synchronous WidgetKit body projections.
    /// There is no blocking I/O inside a synchronous bridge call.
    static func sync<Input: Encodable, Output: Decodable>(
        _ operation: UInt32, _ request: Input, body: Data = Data(), as type: Output.Type
    ) throws -> Output {
        guard coderim_apple_v1_version() == 1 else { throw Failure.incompatible }
        let handle = coderim_apple_v1_begin()
        guard handle != 0 else { throw Failure.capacity }
        defer { _ = coderim_apple_v1_release(handle) }
        return try invoke(operation, request, handle: handle, body: body, as: type)
    }

    static func call<Input: Encodable & Sendable, Output: Decodable & Sendable>(
        _ operation: UInt32, _ request: Input, body: Data = Data(), as type: Output.Type
    ) async throws -> Output {
        guard coderim_apple_v1_version() == 1 else { throw Failure.incompatible }
        try Task.checkCancellation()
        let handle = coderim_apple_v1_begin()
        guard handle != 0 else { throw Failure.capacity }
        defer { _ = coderim_apple_v1_release(handle) }
        return try await withTaskCancellationHandler {
            let value = try invoke(operation, request, handle: handle, body: body, as: type)
            try Task.checkCancellation()
            return value
        } onCancel: {
            _ = coderim_apple_v1_cancel(handle)
        }
    }
}
