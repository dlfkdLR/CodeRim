import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

// Ported from vinzdg/codenotch (MIT) — Model/UsageArchive.swift. Trimmed:
// Codex token activity is dropped for now. The per-provider request-backoff
// came back with the OpenCode provider (Phase 5), which meters a rate-limited
// endpoint.

/// The last good reading for each provider, remembered across launches.
///
/// Without this, a cold start that cannot read a provider shows nothing at all,
/// which is the least useful thing the notch could do. A remembered reading is
/// dimmed and dated, but a dated number you can see beats a blank ring.
struct UsageArchive {
    private struct Entry: Codable {
        let id: String
        let displayName: String
        let glyph: ProviderGlyph
        let fidelity: Fidelity
        let windows: [LimitWindow]
        let fetchedAt: Date
        /// Optional so archives written before this field still decode.
        let headlineID: String?
        /// Whose reading this is (`NotchProvider.accountIdentity()`); nil for providers that cannot
        /// tell accounts apart and for archives written before the field existed.
        let accountIdentity: String?
    }

    typealias Reading = (snapshot: ProviderSnapshot, fetchedAt: Date)

    private static func entry(_ reading: Reading, owners: [String: String]) -> Entry {
        let snapshot = reading.snapshot
        return Entry(id: snapshot.id, displayName: snapshot.displayName, glyph: snapshot.glyph,
                     fidelity: snapshot.fidelity, windows: snapshot.windows, fetchedAt: reading.fetchedAt,
                     headlineID: snapshot.headlineID, accountIdentity: owners[snapshot.id])
    }

    private let defaults: UserDefaults
    private let key = "notchLastGoodReadings"
    private let backoffKey = "notchBackoffUntil"

    init(defaults: UserDefaults = .standard) {
        self.defaults = defaults
    }

    /// When a rate-limited account may be tried again. Kept per provider *and* account — the limit
    /// is per account, and a switch to another account must not inherit the wait — and on disk, so a
    /// penalty in progress survives a relaunch rather than being spent hammering the endpoint.
    func loadBackoffUntil(providerID: String, account: String? = nil) -> Date? {
        guard let date = defaults.object(forKey: backoffStorageKey(providerID, account)) as? Date,
              date > Date()
        else { return nil }
        return date
    }

    func saveBackoffUntil(_ date: Date?, providerID: String, account: String? = nil) {
        let key = backoffStorageKey(providerID, account)
        if let date {
            defaults.set(date, forKey: key)
        } else {
            defaults.removeObject(forKey: key)
        }
        // Waits written before they were per account could belong to anyone; drop them.
        if account != nil { defaults.removeObject(forKey: backoffStorageKey(providerID, nil)) }
    }

    private func backoffStorageKey(_ providerID: String, _ account: String?) -> String {
        account.map { "\(backoffKey).\(providerID).\($0)" } ?? "\(backoffKey).\(providerID)"
    }

    /// Readings with the account each was taken for, so a restore can drop one that belongs to an
    /// account signed out while CodeRim was not running.
    func loadOwned() -> [String: (snapshot: ProviderSnapshot, fetchedAt: Date, accountIdentity: String?)] {
        load().mapValues { ($0.snapshot, $0.fetchedAt, $0.snapshot.accountIdentity) }
    }

    struct Restore {
        fileprivate let data: Data?
        let readings: [String: Reading]
    }

    /// The controller and store both need the startup archive. Re-read the
    /// preference before reuse so an intervening writer still takes effect.
    func restore(reusing previous: Restore? = nil) -> Restore {
        let data = defaults.data(forKey: key)
        if let previous, previous.data == data { return previous }
        return Restore(data: data, readings: data.map(Self.decode) ?? [:])
    }

    func load() -> [String: Reading] { restore().readings }

    private static func decode(_ data: Data) -> [String: Reading] {
        #if CODERIM_RUST_ACCOUNTING
        if let readings = nativeReadings(data) { return readings }
        #endif
        guard let entries = try? JSONDecoder().decode([Entry].self, from: data)
        else { return [:] }

        var result: [String: (snapshot: ProviderSnapshot, fetchedAt: Date)] = [:]
        for entry in entries {
            var snapshot = ProviderSnapshot(
                id: entry.id,
                displayName: entry.displayName,
                // Early extended-provider archives used the shared placeholder.
                glyph: entry.glyph == .third ? NotchProviderCatalog.glyph(for: entry.id) : entry.glyph,
                fidelity: entry.fidelity,
                status: .stale(since: entry.fetchedAt),
                windows: entry.windows,
                headlineID: entry.headlineID
            )
            snapshot.accountIdentity = entry.accountIdentity
            result[entry.id] = (snapshot, entry.fetchedAt)
        }
        return result
    }

    #if CODERIM_RUST_ACCOUNTING
    private static func nativeReadings(_ data: Data) -> [String: Reading]? {
        var rows: [String: Reading] = [:]
        let success = withUnsafeMutablePointer(to: &rows) { context in
            data.withUnsafeBytes { bytes in
                cr_restore_reading_archive(bytes.bindMemory(to: UInt8.self).baseAddress, bytes.count, context) {
                    context, row in
                    guard let context, let row else { return 0 }
                    let r = row.pointee
                    guard let glyph = ProviderGlyph(rawValue: r.glyph.string),
                          let fidelity = Fidelity(rawValue: r.fidelity.string) else { return 0 }
                    let id = r.id.string
                    let date = Date(timeIntervalSinceReferenceDate: r.fetched_at)
                    let windows = UnsafeBufferPointer(start: r.windows, count: r.count).map { w in
                        LimitWindow(id: w.id.string, group: w.group.optionalString, label: w.label.string,
                                    usedFraction: w.fraction.isNaN ? nil : w.fraction,
                                    remaining: w.has_remaining == 0 ? nil : Int(w.remaining),
                                    used: w.has_used == 0 ? nil : Int(w.used),
                                    resetsAt: w.resets_at.isNaN ? nil : Date(timeIntervalSinceReferenceDate: w.resets_at),
                                    duration: w.duration.isNaN ? nil : w.duration,
                                    displayValue: w.display_value.optionalString)
                    }
                    var snapshot = ProviderSnapshot(id: id, displayName: r.name.string,
                        glyph: glyph == .third ? NotchProviderCatalog.glyph(for: id) : glyph,
                        fidelity: fidelity, status: .stale(since: date), windows: windows,
                        headlineID: r.headline.optionalString)
                    snapshot.accountIdentity = r.owner.optionalString
                    context.assumingMemoryBound(to: [String: Reading].self).pointee[id] = (snapshot, date)
                    return 1
                }
            }
        }
        return success == 0 ? nil : rows
    }
    #endif

    func save(_ readings: [String: (snapshot: ProviderSnapshot, fetchedAt: Date)], owners: [String: String] = [:]) {
        // Sorted so an unchanged set of readings encodes to identical bytes —
        // `Dictionary.values` has no stable order, and the byte compare below
        // relies on it.
        let entries = readings
            .sorted { $0.key < $1.key }
            .map { Self.entry($0.value, owners: owners) }
        let encoder = JSONEncoder()
        encoder.outputFormatting = .sortedKeys   // byte-stable, for the compare below
        guard let data = try? encoder.encode(entries) else { return }
        persist(data)
    }

    private func persist(_ data: Data) {
        // Skip an identical write. Every provider fetch calls this, and writing
        // to `UserDefaults.standard` posts `didChangeNotification` app-wide —
        // which `AccountLimitStore` reacts to. An unconditional write here is
        // one side of a feedback loop.
        if defaults.data(forKey: key) == data { return }
        defaults.set(data, forKey: key)
    }

    #if CODERIM_RUST_ACCOUNTING
    /// One instance belongs to each main-actor NotchUsageStore. Other stores may write
    /// the defaults key at any time; persist always compares against its current bytes.
    final class Writer {
        private var state: OpaquePointer?
        private let encoder: JSONEncoder = {
            let encoder = JSONEncoder()
            encoder.outputFormatting = .sortedKeys
            return encoder
        }()

        deinit { cr_reading_archive_free(state) }

        func reset() {
            cr_reading_archive_free(state)
            state = nil
        }

        func save(to archive: UsageArchive, readings: [String: Reading],
                  owners: [String: String], changed: String?) {
            var count = 0
            guard update(readings: readings, owners: owners, changed: changed),
                  let bytes = cr_reading_archive_bytes(state, &count) else {
                reset()
                archive.save(readings, owners: owners)
                return
            }
            archive.persist(Data(bytes: bytes, count: count))
        }

        private func update(readings: [String: Reading], owners: [String: String],
                            changed: String?) -> Bool {
            if let state, let changed {
                return edit(state, key: changed, reading: readings[changed], owners: owners)
            }
            reset()
            state = cr_reading_archive_new()
            guard let state else { return false }
            return readings.allSatisfy { key, reading in
                edit(state, key: key, reading: reading, owners: owners)
            }
        }

        private func edit(_ state: OpaquePointer, key: String, reading: Reading?,
                          owners: [String: String]) -> Bool {
            // The full writer also supports arbitrary dictionary keys and applies the owner
            // using the snapshot ID. Keep its semantics when multiple keys can share an owner.
            guard reading == nil || reading?.snapshot.id == key else { return false }
            var key = key
            return key.withUTF8 { id in
                guard let reading else {
                    return cr_reading_archive_edit(state, id.baseAddress, id.count, nil, 0) != 0
                }
                guard let data = try? encoder.encode(UsageArchive.entry(reading, owners: owners)) else {
                    return false
                }
                return data.withUnsafeBytes { raw in
                    cr_reading_archive_edit(state, id.baseAddress, id.count,
                                            raw.bindMemory(to: UInt8.self).baseAddress, raw.count) != 0
                }
            }
        }
    }
    #endif

    /// Drop what we remember about one provider.
    func forget(_ providerID: String) {
        var readings = load()
        readings.removeValue(forKey: providerID)
        save(readings, owners: readings.compactMapValues { $0.snapshot.accountIdentity })
    }
}

#if CODERIM_RUST_ACCOUNTING
private extension cr_archive_string {
    var string: String { String(decoding: UnsafeBufferPointer(start: bytes, count: count), as: UTF8.self) }
    var optionalString: String? { bytes == nil ? nil : string }
}
#endif
