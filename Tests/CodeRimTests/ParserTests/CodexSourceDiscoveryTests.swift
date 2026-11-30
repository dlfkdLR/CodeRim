import Foundation
import XCTest
@testable import CodeRim

final class CodexSourceDiscoveryTests: XCTestCase {
    func testSourceCountLimitFailsClosed() throws {
        let root = FileManager.default.temporaryDirectory
            .appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? FileManager.default.removeItem(at: root) }
        try FileManager.default.createDirectory(at: root, withIntermediateDirectories: true)
        try Data("{}\n".utf8).write(to: root.appendingPathComponent("one.jsonl"))
        try Data("{}\n".utf8).write(to: root.appendingPathComponent("two.jsonl"))

        XCTAssertThrowsError(
            try CodexSourceDiscovery().discover(in: [root], maximumSourceCount: 1)
        ) { error in
            guard case CodexSourceDiscoveryError.sourceLimitExceeded(1) = error else {
                return XCTFail("Unexpected error: \(error)")
            }
        }
    }

    func testPackageContentsAndSymlinkedRolloutsStayOutsideSourceLimit() throws {
        let files = FileManager.default
        let root = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? files.removeItem(at: root) }
        let package = root.appendingPathComponent("Synthetic.app", isDirectory: true)
        try files.createDirectory(at: package, withIntermediateDirectories: true)
        let inside = package.appendingPathComponent("inside.jsonl")
        let visible = root.appendingPathComponent("visible.jsonl")
        try Data("p".utf8).write(to: inside)
        try Data("row".utf8).write(to: visible)
        try Data().write(to: root.appendingPathComponent(".hidden.jsonl"))
        try files.createSymbolicLink(at: root.appendingPathComponent("linked.jsonl"), withDestinationURL: visible)
        let discovery = CodexSourceDiscovery()
        let outer = try discovery.discover(in: [root], maximumSourceCount: 1)
        XCTAssertEqual(outer.map(\.url), [visible.standardizedFileURL])
        XCTAssertEqual(outer.map(\.size), [3])
        let explicit = try discovery.discover(in: [package], maximumSourceCount: 1)
        XCTAssertEqual(explicit.map(\.url), [inside.standardizedFileURL])
    }
}
