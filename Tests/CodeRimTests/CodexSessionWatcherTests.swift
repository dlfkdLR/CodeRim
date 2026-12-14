import CoreServices
import Foundation
import XCTest
@testable import CodeRim

final class CodexSessionWatcherTests: XCTestCase {
    func testWatcherEmitsWhenANestedSessionFileChanges() async throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)

        let watcher = CodexSessionWatcher(roots: [root])
        let event = expectation(description: "FSEvents notification")
        let eventTask = Task {
            for await _ in watcher.events {
                event.fulfill()
                return
            }
        }
        watcher.start()
        defer {
            watcher.stop()
            eventTask.cancel()
        }

        try await Task.sleep(for: .milliseconds(100))
        let sessions = root.appendingPathComponent("sessions", isDirectory: true)
        try FileManager.default.createDirectory(at: sessions, withIntermediateDirectories: true)
        try Data("{}\n".utf8).write(to: sessions.appendingPathComponent("session.jsonl"))

        await fulfillment(of: [event], timeout: 5)
    }

    func testRemovalUnderPhysicalTemporaryPathMatchesOnlyWatchedDirectory() throws {
        let name = UUID().uuidString
        let root = URL(fileURLWithPath: "/tmp", isDirectory: true).appendingPathComponent(name, isDirectory: true)
        let sessions = root.appendingPathComponent("sessions", isDirectory: true)
        try FileManager.default.createDirectory(at: sessions, withIntermediateDirectories: true)
        defer { try? FileManager.default.removeItem(at: root) }
        let file = sessions.appendingPathComponent("오늘 #1.jsonl")
        try Data("{}\n".utf8).write(to: file)
        let watcher = CodexSessionWatcher(roots: [root], sourceRoots: [sessions])
        let physical = "/private/tmp/\(name)"
        let event = physical + "/sessions/오늘 #1.jsonl"
        XCTAssertTrue(watcher.shouldRefresh(path: event, flags: 0))
        try FileManager.default.removeItem(at: file)
        let removed = FSEventStreamEventFlags(kFSEventStreamEventFlagItemRemoved)
        XCTAssertTrue(watcher.shouldRefresh(path: event, flags: removed))
        XCTAssertFalse(watcher.shouldRefresh(path: physical + "/sessions-old", flags: removed))
        XCTAssertFalse(watcher.shouldRefresh(path: physical + "/other.jsonl", flags: removed))
    }

    func testStoppingWatcherFinishesItsEventStream() async {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try? FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)

        let watcher = CodexSessionWatcher(roots: [root])
        watcher.start()
        let finished = expectation(description: "event stream finished")
        let eventTask = Task {
            for await _ in watcher.events {}
            finished.fulfill()
        }

        watcher.stop()
        await fulfillment(of: [finished], timeout: 2)
        eventTask.cancel()
    }
}
