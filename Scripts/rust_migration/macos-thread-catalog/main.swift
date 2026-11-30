import Foundation

let arguments = CommandLine.arguments
let directory = URL(fileURLWithPath: arguments[1], isDirectory: true)
let benchmark = arguments.last == "bench"
let decoder = JSONDecoder()
let encoder = JSONEncoder()
let manifest = try decoder.decode(
  [String].self, from: Data(contentsOf: directory.appendingPathComponent("cases.json")))
for name in manifest {
  let db = directory.appendingPathComponent(name + ".db")
  let desktop = directory.appendingPathComponent("desktop.db")
  if benchmark {
    guard name.hasPrefix("cost-") else { continue }
    let start = clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID)
    var checksum = 0
    for _ in 0..<4 {
      let rows = CodexStore.threads(in: db, desktopStore: desktop)
      checksum += rows.count + rows.compactMap(\.parentThread).count
    }
    print(name, checksum, Double(clock_gettime_nsec_np(CLOCK_PROCESS_CPUTIME_ID) - start) / 4)
    continue
  }
  for archived in [false, true] {
    for limit: Int? in [0, 3, 63, 128, nil] {
      let threads = CodexStore.threads(
        in: db, desktopStore: desktop, limit: limit, includeArchived: archived)
      let rows = threads.map { row -> [String?] in
        [
          row.id, row.rollout.path, row.cwd, row.title, row.savedProjectName, row.agentName,
          row.parentThread?.id, row.parentThread?.title, row.model, row.effort,
          row.daybreak ? "true" : "false", row.indexedTokens.map { String($0) },
          row.createdAt.map { String($0.timeIntervalSince1970.bitPattern) },
          row.updatedAt.map { String($0.timeIntervalSince1970.bitPattern) },
          row.projectName, row.displayTitle,
        ]
      }
      FileHandle.standardOutput.write(try encoder.encode(rows))
      FileHandle.standardOutput.write(Data([10]))
    }
  }
}
