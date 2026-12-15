import CryptoKit
import Foundation
import os
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

/// A short display label from the first user request, kept in memory only.
/// Attachment and environment messages can precede that request as separate records.
enum CodexChatTitle {
    static let maximumScanBytes = 1_024 * 1_024
    private struct CachedTitle {
        let size: UInt64
        let modified: Date
        let title: String?
        let scannedBytes: UInt64
        let prefixDigest: Data
    }
    private static let cache = OSAllocatedUnfairLock(initialState: [String: CachedTitle]())

    static func request(in text: String) -> String? {
        var text = text.trimmingCharacters(in: .whitespacesAndNewlines)
        if text.hasPrefix("# Files mentioned by the user:") {
            guard let marker = text.range(of: "## My request:") else { return nil }
            text = String(text[marker.upperBound...]).trimmingCharacters(in: .whitespacesAndNewlines)
        }
        guard !text.isEmpty, !text.hasPrefix("# AGENTS.md instructions"),
              !text.hasPrefix("<"), !text.contains("\0"),
              let first = text.split(whereSeparator: \.isNewline).first else { return nil }
        let line = first.trimmingCharacters(in: .whitespaces)
        guard !line.isEmpty else { return nil }
        return line.count > 160 ? String(line.prefix(159)) + "…" : line
    }

    private static func title(in line: Data) -> String? {
        guard let json = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
              let payload = json["payload"] as? [String: Any] else { return nil }
        if json["type"] as? String == "event_msg", payload["type"] as? String == "user_message",
           let message = payload["message"] as? String {
            return request(in: message)
        }
        if json["type"] as? String == "response_item",
           payload["type"] as? String == "message", payload["role"] as? String == "user",
           let content = payload["content"] as? [[String: Any]] {
            for part in content where part["type"] as? String == "input_text" {
                if let text = part["text"] as? String, let label = request(in: text) { return label }
            }
        }
        return nil
    }

    static func read(_ url: URL) -> String? {
        #if CODERIM_RUST_ACCOUNTING
        let path = url.path
        if url.isFileURL && !path.utf8.contains(0) {
            var title: String?
            url.withUnsafeFileSystemRepresentation { filename in
                func resolve(_ canonical: UnsafePointer<CChar>?) {
                    withUnsafeMutablePointer(to: &title) { result in
                        cr_codex_attachment_title(filename, canonical, result, { Task.isCancelled }, { bytes, count, slot, write in
                            guard let bytes, let write,
                                  var label = CodexChatTitle.title(in: Data(bytes: bytes, count: count)) else { return }
                            label.withUTF8 { write(slot, $0.baseAddress, $0.count) }
                        }, { context, bytes, count in
                            guard let context, let bytes else { return }
                            context.assumingMemoryBound(to: String?.self).pointee =
                                String(decoding: UnsafeBufferPointer(start: bytes, count: count), as: UTF8.self)
                        })
                    }
                }
                // Cache equality follows Swift String, including canonically equivalent path spellings.
                if path.utf8.allSatisfy({ $0 < 128 }) { resolve(nil) }
                else { path.precomposedStringWithCanonicalMapping.withCString { resolve($0) } }
            }
            return title
        }
        #endif
        guard let attributes = try? FileManager.default.attributesOfItem(atPath: url.path),
              attributes[.type] as? FileAttributeType == .typeRegular,
              let size = attributes[.size] as? NSNumber,
              let modified = attributes[.modificationDate] as? Date,
              let inode = attributes[.systemFileNumber] as? NSNumber,
              let device = attributes[.systemNumber] as? NSNumber else { return nil }
        let key = "\(url.path)|\(device)|\(inode)"
        let saved = cache.withLock { $0[key] }
        if let saved {
            if size.uint64Value == saved.size, modified == saved.modified { return saved.title }
            if size.uint64Value > saved.size, saved.title == nil,
               saved.size >= UInt64(maximumScanBytes) { return nil }
        }
        guard let handle = TranscriptLines.openHandle(url)?.handle else { return nil }
        defer { try? handle.close() }
        if let saved, saved.title != nil, size.uint64Value > saved.size,
           let prefix = try? handle.read(upToCount: Int(saved.scannedBytes)),
           prefix.count == Int(saved.scannedBytes), Data(SHA256.hash(data: prefix)) == saved.prefixDigest {
            // Validate only the small prefix containing the request, without
            // decoding every record again as active transcripts append output.
            let updated = CachedTitle(size: size.uint64Value, modified: modified, title: saved.title,
                                      scannedBytes: saved.scannedBytes, prefixDigest: saved.prefixDigest)
            cache.withLock { $0[key] = updated }
            return saved.title
        }
        var cursor = TranscriptLineCursor()
        var title: String?
        do {
            // Read one chunk at a time so a short request does not read the whole prefix.
            let end = min(size.uint64Value, UInt64(maximumScanBytes))
            while title == nil, cursor.readOffset < end {
                let previous = cursor.readOffset
                try cursor.read(handle, through: min(end, previous + UInt64(TranscriptLineCursor.chunkBytes))) { line in
                    if title == nil { title = Self.title(in: line) }
                }
                guard cursor.readOffset > previous else { break }
            }
        } catch { return nil }
        guard (try? handle.seek(toOffset: 0)) != nil,
              let prefix = try? handle.read(upToCount: Int(cursor.readOffset)),
              prefix.count == Int(cursor.readOffset) else { return nil }
        let resolved = CachedTitle(size: size.uint64Value, modified: modified, title: title,
                                   scannedBytes: cursor.readOffset, prefixDigest: Data(SHA256.hash(data: prefix)))
        cache.withLock {
            if $0.count >= 1_024 { $0.removeAll(keepingCapacity: true) }
            $0[key] = resolved
        }
        return title
    }
}
