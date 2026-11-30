import Combine
import CryptoKit
import Foundation

struct LocalReading { let total: Int }
final class TestProvider {
    var id: String
    init(_ id: String) { self.id = id }
}
typealias NotchProvider = FixtureIdentity
protocol FixtureIdentity: AnyObject { var id: String { get } }
extension TestProvider: FixtureIdentity {}
struct ProviderSnapshot {
    let id: String
    let sequence: Int
    var localTokenUsage: LocalReading?
    var todaysTokens: Int?
}

var sequence: Int = 0
func snapshot(_ id: String) -> ProviderSnapshot {
    sequence += 1
    return .init(id: id, sequence: sequence)
}
var generator: UInt64 = 0x31415926
func choose(_ upper: Int) -> Int {
    generator = generator &* 6364136223846793005 &+ 1442695040888963407
    return Int((generator >> 32) % UInt64(upper))
}
let bench = CommandLine.arguments.count > 1
let sizes = bench ? [Int(CommandLine.arguments[1])!] : [0, 1, 4, 16, 32, 69, 70, 130]
var hasher = SHA256()
var records = 0
var observedRows = 0
var aggregateTime: UInt64 = 0
for size in sizes {
    let ids = (0..<size).map { "provider-\($0)" }
    let fixtures = ids.map(TestProvider.init)
    let store = NotchUsageStore(fixtures)
    var count = 0
    let observation = store.$snapshots.sink { rows in
        count += 1
        if !bench {
            var bytes: [UInt8] = []
            for row in rows {
                bytes += row.id.utf8
                bytes += "/\(row.sequence)/\(row.todaysTokens ?? -1);".utf8
            }
            hasher.update(data: bytes + [10])
            observedRows += rows.count
        }
    }
    store.order = Array(ids.reversed())
    store.snapshots = Array(ids.reversed()).map(snapshot)
    let start = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID)
    for index in 0..<(bench ? 1400 : 540) {
        let key = ids.isEmpty ? "outside" : ids[choose(ids.count)]
        if !bench {
            switch index % 47 {
            case 0:
                store.order = ["absent", "é", "e\u{301}"] + ids.filter { _ in choose(3) == 1 }
            case 1:
                if fixtures.count > 2 { fixtures[1].id = fixtures[2].id }
            case 2:
                if fixtures.count > 2 { fixtures[1].id = ids[1] }
            case 3:
                store.snapshots = [snapshot("é"), snapshot("e\u{301}"), snapshot(key)] + store.snapshots
            case 4:
                store.localTokenReadings[key] = LocalReading(total: index)
            case 5:
                store.snapshots.removeAll { $0.id == key }
            case 6:
                store.order = ids.reversed()
            case 7:
                store.snapshots = ids.map(snapshot)
            default: break
            }
            _ = store.providerIDs()
        }
        let result = !bench && index % 13 == 0 ? nil : snapshot(!bench && index % 7 == 0 ? "unregistered" : key)
        store.publish(result, for: key)
    }
    aggregateTime += clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID) - start
    records += count
    withExtendedLifetime(observation) {}
}
if bench {
    print(sequence, records, Double(aggregateTime) / 1400.0)
} else {
    print(records, observedRows, hasher.finalize().map { String(format:"%02x", $0) }.joined())
}
