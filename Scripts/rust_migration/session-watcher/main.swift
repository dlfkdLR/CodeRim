import CoreServices
import Foundation

struct Case: Codable {
    var roots: [String]
    var paths: [String]
    var flags: [UInt32]
    var repeatCount: Int?
}

actor Events {
    private var count = 0
    func receive() { count += 1 }
    func current() -> Int { count }
}

func emit(_ object: Any) throws {
    FileHandle.standardOutput.write(try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys]))
    FileHandle.standardOutput.write(Data([10]))
}

if CommandLine.arguments[1] == "live" {
    let root = URL(fileURLWithPath: CommandLine.arguments[2])
    let source = URL(fileURLWithPath: CommandLine.arguments[3])
    let watcher = CodexSessionWatcher(roots: [root], sourceRoots: [source])
    let events = Events()
    let subscriber = Task.detached {
        for await _ in watcher.events { await events.receive() }
    }
    watcher.start()
    try emit(["ready": true])
    while let cmd = readLine() {
        if cmd == "stop" {
            watcher.stop()
            await subscriber.value
            try emit(["stopped": true, "count": await events.current()])
            break
        }
        try emit(["count": await events.current()])
    }
} else {
    while let line = readLine() {
        let payload = try JSONDecoder().decode(Case.self, from: Data(line.utf8))
        let roots = payload.roots.map { URL(fileURLWithPath: $0) }
        let watcher = CodexSessionWatcher(roots: roots)
        var bits: [Bool] = []
        var positive = 0
        let cpu = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID)
        for iter in 0..<(payload.repeatCount ?? 1) {
            for path in payload.paths {
                for flags in payload.flags {
                    let value = watcher.shouldRefresh(path: path, flags: flags)
                    if iter == 0 { bits.append(value) }
                    if value { positive += 1 }
                }
            }
        }
        let ns = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID) - cpu
        try emit(["bits": bits, "positives": positive, "cpuNs": ns])
    }
}
