import CodexBarCore
import XCTest

final class AiAndUsageTests: XCTestCase {
    private actor Fixture: ProviderHTTPTransport {
        private(set) var queries = [String]()
        let pages: [String]

        init(_ pages: [String]) { self.pages = pages }

        func data(for request: URLRequest) async throws -> (Data, URLResponse) {
            let url = try XCTUnwrap(request.url)
            XCTAssertEqual(url.host, "api.aiand.com")
            XCTAssertEqual(url.path, "/logs")
            XCTAssertEqual(request.value(forHTTPHeaderField: "Authorization"), "Bearer fixture")
            queries.append(try XCTUnwrap(url.query))
            let response = try XCTUnwrap(HTTPURLResponse(
                url: url, statusCode: 200, httpVersion: nil, headerFields: nil))
            return (Data(pages[min(queries.count, pages.count) - 1].utf8), response)
        }
    }

    private let first = """
        {"data":[{"id":"one","cost":"1.25","currency":"usd"}],
         "has_more":true,"next_after":"t+00","next_after_id":"first+id"}
        """

    func testRepeatedPairIncludesFreshChargesOnceAndStopsBeforeAnotherRequest() async throws {
        let page = """
            {"data":[{"id":"one","cost":"1.25","currency":"USD"},{"id":"two","cost":"1.25","currency":"USD"}],
             "has_more":true,"next_after":"t+00","next_after_id":"first+id"}
            """
        let transport = Fixture([first, page])
        let result = try await AiAndUsageFetcher.fetchUsage("fixture", transport: transport, distinctRequests: true)
        let queries = await transport.queries
        XCTAssertEqual(queries, [
            "range=30days&limit=100",
            "range=30days&limit=100&after=t%2B00&after_id=first%2Bid"
        ])
        XCTAssertEqual(result.last30DaysSpend?.amount, Decimal(string: "2.50"))
        XCTAssertEqual(result.last30DaysSpend?.currencyCode, "USD")
        XCTAssertFalse(result.isComplete)
    }

    func testTiedTimestampsAndRowsWithoutIdentitiesAreIndependent() async throws {
        let middle = """
            {"data":[{"id":"later","cost":null,"currency":"USD"},{"id":7,"cost":"1.20","currency":"usd"}],
             "has_more":true,"next_after":"t+00","next_after_id":"second+id"}
            """
        let last = """
            {"data":[{"id":"later","cost":"0.10","currency":"usd"},{"id":"one","cost":"1.25","currency":"usd"},
                     {"cost":"1.20","currency":"usd"},{"cost":"1.20","currency":"usd"}],"has_more":false}
            """
        let transport = Fixture([first, middle, last])
        let result = try await AiAndUsageFetcher.fetchUsage("fixture", transport: transport, distinctRequests: true)
        let queries = await transport.queries
        XCTAssertEqual(queries.count, 3)
        XCTAssertEqual(result.last30DaysSpend?.amount, Decimal(string: "4.95"))
        XCTAssertTrue(result.isComplete)
    }

    func testPinnedDefaultStillUsesItsPageCap() async throws {
        let transport = Fixture([first])
        let result = try await AiAndUsageFetcher.fetchUsage("fixture", transport: transport)
        let queries = await transport.queries
        XCTAssertEqual(queries.count, AiAndUsageFetcher.maxPages)
        XCTAssertEqual(result.last30DaysSpend?.amount, Decimal(string: "12.50"))
        XCTAssertFalse(result.isComplete)
    }
}
