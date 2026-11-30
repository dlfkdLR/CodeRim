import CodeRimUsageCore
import Darwin
import Foundation

let database = try SQLiteDatabase(url: URL(fileURLWithPath: CommandLine.arguments[1]))
FileHandle.standardOutput.write(Data("ready\n".utf8))
while let line = readLine() {
    let count = Int(line) ?? 1
    var result = [String]()
    let start = DispatchTime.now().uptimeNanoseconds
    let cpu = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID)
    var history = Set<[String]>()
    do {
        for _ in 0..<count {
            let state = try await database.importPolicy()
            result = [String(state.dataEpoch), state.cutoff.map { String($0.timeIntervalSinceReferenceDate.bitPattern, radix: 16) } ?? "nil"]
            history.insert(result)
        }
    } catch let error as SQLiteDatabaseError {
        switch error {
        case .statement(let reason): result = ["statement", reason]
        case .step(let reason): result = ["step", reason]
        default: result = ["other", error.localizedDescription]
        }
    } catch { result = ["unexpected", error.localizedDescription] }
    let used = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID) - cpu
    let elapsed = DispatchTime.now().uptimeNanoseconds - start
    let row: [String: Any] = ["result": result, "seen": Array(history), "cpuNs": used, "elapsedNs": elapsed]
    FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: row))
    FileHandle.standardOutput.write(Data([10]))
}
