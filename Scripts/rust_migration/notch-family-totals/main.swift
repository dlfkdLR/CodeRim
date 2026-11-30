import Foundation

struct RootSpec: Decodable {
    let row: String
    let raw: String?
    let parent: String?
    let remote: String?
}

struct Input: Decodable {
    let provider: String
    let roots: [RootSpec]
}

let database = URL(fileURLWithPath: CommandLine.arguments[1])
let encoder = JSONEncoder()
encoder.outputFormatting = [.sortedKeys]
while let line = readLine() {
    let input = try JSONDecoder().decode(Input.self, from: Data(line.utf8))
    let provider = UsageProvider(rawValue: input.provider)!
    let sessions = input.roots.map { item in
        AgentSession(id: item.row, name: item.row, detail: "", state: .busy,
                     waitingFor: nil, since: .distantPast,
                     codexThreadID: provider == .codex ? item.raw : nil,
                     parentThread: item.parent.map { .init(id: $0, title: $0) },
                     remoteHostID: item.remote, usageSessionID: provider == .claude ? item.raw : nil)
    }
    let result = SessionTokenReader.totals(for: sessions, provider: provider, databaseURL: database)
    print(String(decoding: try encoder.encode(result), as: UTF8.self))
    fflush(stdout)
}

