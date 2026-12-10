import Foundation

struct Input: Decodable { var base64: String; var offset: Int }
struct Output: Encodable {
    let turn: String?
    let stamp: UInt64?
    let model: String?
    let fast: Bool?
    let queue: [UInt64]
}
func writeProjections() throws {
    let inputs = try JSONDecoder().decode([Input].self, from: FileHandle.standardInput.readDataToEndOfFile())
    var rows = [Output]()
    for input in inputs {
        let bytes = Data(base64Encoded: input.base64)!
        let padded = Data(repeating: 91, count: input.offset) + bytes + Data([0, 10, 34])
        let tail = padded[input.offset..<(input.offset + bytes.count)]
        let event = ClaudeTranscript.event(inTail: tail)
        let details = ClaudeTranscript.details(inTail: tail)
        let queued = ClaudeTranscript.queuedInstructions(inTail: tail)
        rows.append(Output(turn: event.map { $0.turn == .finished ? "finished" : "in-flight" },
                           stamp: event?.timestamp?.timeIntervalSinceReferenceDate.bitPattern,
                           model: details?.model, fast: details?.fast,
                           queue: queued.map { $0.timeIntervalSinceReferenceDate.bitPattern }))
    }
    let encoder = JSONEncoder()
    encoder.outputFormatting = [.sortedKeys]
    FileHandle.standardOutput.write(try encoder.encode(rows))
}
