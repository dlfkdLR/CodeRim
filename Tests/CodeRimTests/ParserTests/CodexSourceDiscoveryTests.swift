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

    func testRebuildRejectsAnUnreadableSubdirectoryWithoutChangingNormalDiscovery() throws {
        let files = FileManager.default
        let root = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? files.removeItem(at: root) }
        let denied = root.appendingPathComponent("blocked", isDirectory: true)
        let visible = root.appendingPathComponent("visible.jsonl")
        let nested = denied.appendingPathComponent("inside.jsonl")
        try files.createDirectory(at: denied, withIntermediateDirectories: true)
        try Data().write(to: visible)
        try Data().write(to: nested)
        try files.setAttributes([.posixPermissions: 0], ofItemAtPath: denied.path)
        defer { try? files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: denied.path) }
        try XCTSkipIf(files.isReadableFile(atPath: denied.path), "Process can read mode 000 directories")

        let discovery = CodexSourceDiscovery()
        XCTAssertEqual(try discovery.discover(in: [root]).map(\.url), [visible.standardizedFileURL])
        XCTAssertThrowsError(try discovery.discover(in: [root], forRebuild: true))
        XCTAssertThrowsError(try discovery.discover(in: [denied], forRebuild: true))
        try files.setAttributes([.posixPermissions: 0o700], ofItemAtPath: denied.path)
        XCTAssertEqual(try discovery.discover(in: [root], forRebuild: true).count, 2)
    }

    func testRebuildKeepsOptionalRootsAndFiltersButRejectsANonDirectoryRoot() throws {
        let files = FileManager.default
        let home = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? files.removeItem(at: home) }
        let discovery = CodexSourceDiscovery()
        let roots = discovery.defaultRoots(homeDirectory: home)
        let sessions = roots[0]
        let package = sessions.appendingPathComponent("Synthetic.app", isDirectory: true)
        try files.createDirectory(at: package, withIntermediateDirectories: true)
        let visible = sessions.appendingPathComponent("visible.jsonl")
        try Data().write(to: visible)
        try Data().write(to: sessions.appendingPathComponent(".hidden.jsonl"))
        try Data().write(to: package.appendingPathComponent("inside.jsonl"))
        try files.createSymbolicLink(at: sessions.appendingPathComponent("linked.jsonl"), withDestinationURL: visible)
        try files.createSymbolicLink(at: sessions.appendingPathComponent("broken.jsonl"), withDestinationURL: roots[1])
        let found = try discovery.discover(in: roots, maximumSourceCount: 1, forRebuild: true)
        XCTAssertEqual(found.map(\.url), [visible.standardizedFileURL])
        XCTAssertThrowsError(try discovery.discover(in: [visible], forRebuild: true))
    }

    func testRebuildDistinguishesAMissingRootFromADanglingRootLink() throws {
        let files = FileManager.default
        let home = files.temporaryDirectory.appendingPathComponent(UUID().uuidString, isDirectory: true)
        defer { try? files.removeItem(at: home) }
        let discovery = CodexSourceDiscovery()
        let roots = discovery.defaultRoots(homeDirectory: home)
        let target = home.appendingPathComponent("archive", isDirectory: true)
        try files.createDirectory(at: roots[0], withIntermediateDirectories: true)
        let visible = roots[0].appendingPathComponent("visible.jsonl")
        try Data().write(to: visible)
        let missing = try discovery.discover(in: roots, forRebuild: true)
        XCTAssertEqual(missing.map(\.url), [visible.standardizedFileURL])

        try files.createSymbolicLink(at: roots[1], withDestinationURL: target)
        XCTAssertEqual(try discovery.discover(in: roots), missing)
        XCTAssertThrowsError(try discovery.discover(in: roots, forRebuild: true)) { error in
            guard case CodexSourceDiscoveryError.incompleteScan = error else {
                return XCTFail("Unexpected error: \(error)")
            }
        }

        try files.removeItem(at: roots[1])
        XCTAssertEqual(try discovery.discover(in: roots, forRebuild: true), missing)
    }
}
