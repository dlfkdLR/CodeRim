import Foundation
import XCTest
@testable import CodeRim

final class AccountLimitsResponseParserTests: XCTestCase {
    private let parser = AccountLimitsResponseParser()

    func testOnlyConsistentPlansFromTheSelectedLimitsReplyAreReported() throws {
        let cases: [(String, String?)] = [
            (#""rateLimits":{"planType":"pro"}"#, "pro"),
            (#""rateLimitsByLimitId":{"codex":{"planType":"prolite"}}"#, "prolite"),
            (#""rateLimits":{"planType":null},"rateLimitsByLimitId":{"a":{"planType":"promax"}}"#, "promax"),
            (#""rateLimitsByLimitId":{"a":{"planType":"pro"},"b":{"planType":"pro"}}"#, "pro"),
            (#""rateLimits":{"planType":"plus"},"rateLimitsByLimitId":{"a":{"planType":"pro"}}"#, nil),
            (#""rateLimitsByLimitId":{"a":{"planType":"pro"},"b":{"planType":false}}"#, nil),
            (#""rateLimits":{"planType":"unexpected label"}"#, nil),
            (#""rateLimits":{"planType":"pro\n"}"#, nil),
            (#""planType":"pro","rateLimits":{}"#, nil)
        ]
        let first = #"{"id":2,"result":{"rateLimits":{"planType":"pro"}}}"#
        for (views, expected) in cases {
            for id in ["2", "2.0"] { // Rust projection and Foundation fallback
                let line = #"{"id":\#(id),"result":{\#(views)}}"#
                let reply = try parser.parse(Data((first + "\n" + line).utf8))
                XCTAssertEqual(reply.reportedPlan, expected, line)
            }
        }
    }

    func testParsesEveryReportedWindowWithoutInventingPrimarySemantics() throws {
        let response = #"{"id":2,"result":{"rateLimitsByLimitId":{"codex":{"limitName":"Codex","primary":{"usedPercent":14,"windowDurationMins":10080,"resetsAt":1788466804},"secondary":null},"codex_bengalfox":{"limitName":"GPT-5.3-Codex-Spark","primary":{"usedPercent":0,"windowDurationMins":300,"resetsAt":1788000000},"secondary":{"usedPercent":1.5,"windowDurationMins":10080,"resetsAt":1788466804}}},"rateLimitResetCredits":{"availableCount":1,"unlimited":false,"expiresAt":1790000000}}}"#

        let snapshot = try parser.parse(Data((response + "\n").utf8), fetchedAt: Date(timeIntervalSince1970: 1))

        XCTAssertEqual(snapshot.windows.count, 3)
        let codex = try XCTUnwrap(snapshot.windows.first(where: { $0.limitID == "codex" }))
        XCTAssertEqual(codex.windowLabel, "Weekly")
        XCTAssertEqual(codex.remainingPercent, 86)
        XCTAssertFalse(snapshot.windows.contains(where: {
            $0.limitID == "codex" && $0.windowDurationMinutes == 300
        }))
        XCTAssertEqual(snapshot.resetCredits?.availableCount, 1)
        XCTAssertEqual(snapshot.fetchedAt, Date(timeIntervalSince1970: 1))
    }

    func testFallsBackToLegacyRateLimitsAndDeduplicatesEquivalentWindows() throws {
        let response = #"{"id":2,"result":{"rateLimits":{"primary":{"usedPercent":25,"windowDurationMins":300,"resetsAt":100},"secondary":{"usedPercent":25,"windowDurationMins":300,"resetsAt":100}}}}"#
        let snapshot = try parser.parse(Data(response.utf8))

        XCTAssertEqual(snapshot.windows.count, 1)
        XCTAssertEqual(snapshot.windows.first?.displayName, "Codex")
        XCTAssertEqual(snapshot.windows.first?.remainingPercent, 75)
    }

    func testIgnoresNotificationsAndUsesResponseIDTwo() throws {
        let lines = [
            #"{"method":"account/rateLimits/updated","params":{"rateLimits":{}}}"#,
            #"{"id":1,"result":{"userAgent":"test"}}"#,
            #"{"id":2,"result":{"rateLimitsByLimitId":{}}}"#
        ].joined(separator: "\n")

        let snapshot = try parser.parse(Data(lines.utf8))
        XCTAssertTrue(snapshot.windows.isEmpty)
    }

    func testRemainingPercentUnknownLimitAndMissingResetAreHandledGenerically() throws {
        let response = #"{"id":2,"result":{"rateLimitsByLimitId":{"future_limit":{"primary":{"remainingPercent":100,"windowDurationMins":300},"secondary":{"usedPercent":100,"windowDurationMins":10080}}}}}"#
        let snapshot = try parser.parse(Data(response.utf8))

        XCTAssertEqual(snapshot.windows.count, 2)
        XCTAssertEqual(snapshot.windows.map(\.displayName), ["Future Limit", "Future Limit"])
        XCTAssertEqual(snapshot.windows.first?.remainingPercent, 100)
        XCTAssertEqual(snapshot.windows.last?.remainingPercent, 0)
        XCTAssertTrue(snapshot.windows.allSatisfy { $0.resetsAt == nil })
    }

    func testMalformedWindowDoesNotDiscardOtherWindows() throws {
        let response = #"{"id":2,"result":{"rateLimitsByLimitId":{"codex":{"primary":{"usedPercent":"changed","windowDurationMins":300},"secondary":{"usedPercent":50,"windowDurationMins":10080}}}}}"#
        let snapshot = try parser.parse(Data(response.utf8))

        XCTAssertEqual(snapshot.windows.count, 1)
        XCTAssertEqual(snapshot.windows.first?.windowLabel, "Weekly")
        XCTAssertEqual(snapshot.windows.first?.remainingPercent, 50)
    }

    func testServerErrorAndMalformedResponseFailClosed() {
        let serverError = #"{"id":2,"error":{"message":"not signed in"}}"#
        XCTAssertThrowsError(try parser.parse(Data(serverError.utf8))) { error in
            XCTAssertEqual(error as? AccountLimitError, .server("not signed in"))
        }
        XCTAssertThrowsError(try parser.parse(Data(#"{"id":1,"result":{}}"#.utf8))) { error in
            XCTAssertEqual(error as? AccountLimitError, .malformedResponse)
        }
    }

    func testExplicitNullCreditAliasesAndEquivalentMissingResetKeepTheFirstWindow() throws {
        let reply = """
            {"id":2,"result":{"rateLimits":{"modelName":"  Workspace  ",
            "primary":{"windowDurationMins":300,"remainingPercent":12.25},
            "secondary":{"windowDurationMins":300,"usedPercent":25,"resetsAt":-1}},
            "rateLimitResetCredits":{"availableCount":null,"count":8,"expiresAt":null,"expiry":900,"unlimited":true}}}
            """.replacingOccurrences(of: "\n", with: "")
        let snapshot = try parser.parse(Data(reply.utf8))
        XCTAssertEqual(snapshot.windows.count, 1)
        let first = try XCTUnwrap(snapshot.windows.first)
        XCTAssertEqual(first.displayName, "Workspace")
        XCTAssertEqual(first.id, "codex|300|-1.0")
        XCTAssertEqual(first.usedPercent, 87.75)
        XCTAssertNil(first.resetsAt)
        let credit = try XCTUnwrap(snapshot.resetCredits)
        XCTAssertTrue(credit.unlimited)
        XCTAssertNil(credit.availableCount)
        XCTAssertNil(credit.expiresAt)
    }
}
