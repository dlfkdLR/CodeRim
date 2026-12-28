// Offline comparison against the pinned legacy macOS package. The executable
// exists only in the temporary directory created by mac-reference.sh.
import Foundation

@testable import CodexBarCore

typealias Object = [String: Any]
let now = Date(timeIntervalSince1970: 1_768_478_400)
enum Invalid: Error { case fixture, mismatch, unknown }

struct Response: Sendable {
  let endpoint: String
  let status: Int
  let data: Data
  let method: String

  init(_ call: Object) throws {
    guard let url = call["url"] as? String else { throw Invalid.fixture }
    endpoint = url
    status = call["status"] as? Int ?? 200
    method = call["method"] as? String ?? "GET"
    if let raw = call["raw"] as? String {
      data = Data(raw.utf8)
    } else if let bytes = call["bytes"] as? [UInt8] {
      data = Data(bytes)
    } else {
      data = try JSONSerialization.data(
        withJSONObject: call["body"] ?? NSNull(), options: [.fragmentsAllowed])
    }
  }
}

final class Stub: ProviderHTTPTransport, @unchecked Sendable {
  private let lock = NSLock()
  private var pending: [Response]
  init(_ fixtures: [Response]) { pending = fixtures }
  func data(for request: URLRequest) async throws -> (Data, URLResponse) {
    try respond(request)
  }
  func respond(_ request: URLRequest) throws -> (Data, URLResponse) {
    guard let url = request.url else { throw Invalid.fixture }
    let reply = try lock.withLock {
      guard
        let idx = pending.firstIndex(where: { row in
          let expected = URL(string: row.endpoint)
          if url.host == "api.groq.com" {
            let requested = URLComponents(url: url, resolvingAgainstBaseURL: false)?.queryItems?
              .first(where: { $0.name == "query" })?.value
            let query = URLComponents(string: row.endpoint)?.queryItems?.first(where: {
              $0.name == "query"
            })?.value
            return requested == query && requested != nil
          }
          return expected?.host == url.host
            && (expected?.path == url.path || expected?.path == "/" && url.path.isEmpty)
            && request.httpMethod == row.method
        })
      else { throw Invalid.fixture }
      return pending.remove(at: idx)
    }
    return (
      reply.data,
      HTTPURLResponse(
        url: url, statusCode: reply.status, httpVersion: "HTTP/1.1",
        headerFields: ["Content-Type": "application/json"])!
    )
  }
}

// A few old readers use ProviderHTTPClient.shared. Intercept their calls
// through Apple's documented test transport hook as in the XCTest suite.
final class FixtureProtocol: URLProtocol, @unchecked Sendable {
  private static let lock = NSLock()
  nonisolated(unsafe) private static var transport: Stub?
  static func install(_ stub: Stub) {
    lock.withLock { transport = stub }
  }
  override class func canInit(with request: URLRequest) -> Bool { true }
  override class func canonicalRequest(for request: URLRequest) -> URLRequest { request }
  override func startLoading() {
    do {
      guard let stub = Self.lock.withLock({ Self.transport }) else { throw Invalid.fixture }
      let (data, response) = try stub.respond(request)
      client?.urlProtocol(self, didReceive: response, cacheStoragePolicy: .notAllowed)
      client?.urlProtocol(self, didLoad: data)
      client?.urlProtocolDidFinishLoading(self)
    } catch { client?.urlProtocol(self, didFailWithError: error) }
  }
  override func stopLoading() {}
}

struct Fixture {
  let id: String
  let calls: [Response]
  let expected: Object
  let legacyText: String
  let stub: Stub
  var first: Data { calls[0].data }
  var second: Data { calls[1].data }
  var third: Data { calls[2].data }
  init(_ row: Object) throws {
    guard let id = row["id"] as? String, let calls = row["calls"] as? [Object], !calls.isEmpty,
      let expected = row["expected"] as? Object
    else { throw Invalid.fixture }
    self.id = id
    self.calls = try calls.map(Response.init)
    self.expected = expected
    self.legacyText = row["legacyText"] as? String ?? ""
    self.stub = Stub(self.calls)
  }

  func value(_ number: Double, _ key: String = "percent") throws {
    guard let expected = expected[key] as? NSNumber, abs(expected.doubleValue - number) < 1e-7
    else { throw Invalid.mismatch }
  }
  func amount(_ number: Double, _ unit: String, _ key: String = "value") throws {
    guard let label = expected[key] as? String, let first = label.split(separator: " ").first,
      let n = Double(first), abs(n - number) < 1e-7, label.contains(" " + unit)
    else { throw Invalid.mismatch }
  }

  // Some legacy meters used a zero percent placeholder. Compare their actual
  // amount, status or count to the Rust value without inventing a cap.
  func verify() async throws {
    let key = "synthetic-key"
    switch id {
    case "factory":
      let v = try JSONDecoder().decode(FactoryBillingLimitsResponse.self, from: second)
      guard let n = v.limits?.standard.fiveHour.usedPercent else { throw Invalid.fixture }
      try value(n)
    case "vertexai":
      try value(
        VertexAIUsageFetcher.parseQuotaUsage(usageData: first, limitData: second)
          .requestsUsedPercent)
    case "kiro":
      let v = try KiroUsageLimitsAPI.parse(first)
      try value(v.planUsed * 100 / v.planLimit)
    case "moonshot":
      try amount(MoonshotUsageFetcher._parseSummaryForTesting(first).availableBalance, "USD")
    case "deepseek":
      let v = try DeepSeekUsageFetcher._parseSnapshotForTesting(first)
      try amount(v.totalBalance, v.currency)
    case "deepinfra":
      let v = try DeepInfraUsageFetcher._parseSnapshotForTesting(
        checklistData: first, usageData: second, now: now)
      try amount(v.availableBalanceUSD, "USD")
      try amount(v.currentMonthCostUSD, "USD", "last_value")
    case "groq":
      let v = try await GroqUsageFetcher.fetchUsage(
        apiKey: key, environment: [:], transport: stub, updatedAt: now)
      try amount(v.requestsPerMinute, "requests/min")
      try amount(v.cacheHitsPerMinute, "hits/min", "last_value")
    case "mistral":
      try value(MistralUsageFetcher.parseVibeUsage(data: third).usagePercentage)
    case "azureopenai":
      let v = try await AzureOpenAIUsageFetcher.fetchUsage(
        apiKey: key, endpoint: URL(string: "https://fixture.openai.azure.com")!,
        deploymentName: "model", transport: stub, updatedAt: now)
      guard let model = v.model, model == expected["value"] as? String else {
        throw Invalid.mismatch
      }
    case "wayfinder":
      let v = try WayfinderUsageFetcher._makeSnapshotForTesting(
        healthData: first, modelsData: second, savingsData: third, metricsText: nil, updatedAt: now)
      guard v.gatewayStatus == expected["value"] as? String else { throw Invalid.mismatch }
      try amount(v.saved, "USD", "last_value")
    default:
      let result = try await reference()
      if let price = result.providerCost, expected["percent"] == nil {
        try amount(price.used, price.currencyCode)
      } else {
        guard let reading = result.primary else {
          throw Invalid.mismatch
        }
        try value(reading.usedPercent)
        if let mins = reading.windowMinutes, mins > 0, expected["minutes"] != nil {
          try value(Double(mins), "minutes")
        }
      }
    }
  }

  func reference() async throws -> UsageSnapshot {
    let key = "synthetic-key"
    let proxy = URL(string: "https://proxy.invalid/")!
    FixtureProtocol.install(stub)
    switch id {
    case "abacus":
      let detection = BrowserDetection(
        homeDirectory: "/empty", fileExists: { _ in false }, directoryContents: { _ in nil })
      return try await AbacusUsageFetcher.fetchUsage(
        cookieHeaderOverride: "fixture=synthetic", browserDetection: detection
      ).toUsageSnapshot()
    case "bedrock":
      return try await BedrockUsageFetcher.fetchUsage(
        credentials: .init(
          accessKeyID: "synthetic", secretAccessKey: "synthetic", sessionToken: nil),
        region: "us-west-2", budget: 100, environment: [:], now: now, cloudWatchTransport: stub
      ).toUsageSnapshot()
    case "gemini-cli": return try GeminiStatusProbe.parse(text: legacyText).toUsageSnapshot()
    case "augment":
      let credit = try JSONDecoder().decode(AugmentCreditsResponse.self, from: first)
      return AugmentStatusSnapshot(
        creditsRemaining: credit.credits, creditsUsed: credit.creditsUsed,
        creditsLimit: credit.creditsLimit, billingCycleEnd: nil, accountEmail: nil,
        accountPlan: nil, rawJSON: nil
      ).toUsageSnapshot()
    case "alibaba":
      return try AlibabaCodingPlanUsageFetcher.parseUsageSnapshot(from: first, now: now)
        .toUsageSnapshot()
    case "alibabatokenplan":
      return try AlibabaTokenPlanUsageFetcher.parseUsageSnapshot(from: first, now: now)
        .toUsageSnapshot()
    case "qwencloud":
      return try QwenCloudUsageParser.parse(
        from: first, subscriptionData: second, quotaConfigData: third, now: now
      ).toUsageSnapshot()
    case "mimo":
      return try MiMoUsageFetcher.parseCombinedSnapshot(
        balanceData: first, tokenDetailData: second, tokenUsageData: third, now: now
      ).toUsageSnapshot()
    case "notion":
      return try await NotionUsageFetcher.fetchUsage(
        cookieHeader: "token_v2=synthetic", preferredSpaceID: "ab", now: now, transport: stub
      ).toUsageSnapshot()
    case "stepfun": return try StepFunUsageFetcher._parseSnapshotForTesting(first).toUsageSnapshot()
    case "longcat":
      return try await LongCatUsageFetcher.fetchUsage(
        cookieHeader: "session=fixture", transport: stub, now: now
      ).toUsageSnapshot()
    case "zoommate":
      return try await ZoomMateUsageFetcher.fetchCreditsStatus(
        context: .init(authorization: "Bearer synthetic"), now: now, transport: stub
      ).toUsageSnapshot()
    case "sakana":
      return try SakanaUsageFetcher.parseBillingHTML(
        String(decoding: first, as: UTF8.self), now: now
      ).toUsageSnapshot()
    case "devin":
      return try DevinUsageParser.parse(first, organization: "org-test", now: now).toUsageSnapshot()
    case "kimi":
      return try KimiUsageFetcher._parseCodeAPIUsageForTesting(first, now: now).toUsageSnapshot()
    case "minimax":
      return try MiniMaxUsageParser.parseCodingPlanRemains(data: first, now: now).toUsageSnapshot()
    case "doubao":
      return try DoubaoUsageFetcher.decodeCodingPlanUsage(from: first).toUsageSnapshot(
        updatedAt: now)
    case "fireworks":
      return try FireworksUsageFetcher._parseSummaryForTesting(first, now: now).toUsageSnapshot()
    case "aiand":
      return try await AiAndUsageFetcher.fetchUsage(key, transport: stub, now: now)
        .toUsageSnapshot()
    case "ibmbob":
      return try await IBMBobUsageFetcher._fetchUsageForTesting(
        apiKey: key, transport: stub, now: now
      ).toUsageSnapshot()
    case "elevenlabs":
      return try ElevenLabsUsageFetcher._parseSnapshotForTesting(first, updatedAt: now)
        .toUsageSnapshot()
    case "neuralwatt":
      return try NeuralWattUsageFetcher._parseSnapshotForTesting(first, updatedAt: now)
        .toUsageSnapshot()
    case "zenmux":
      return try await ZenMuxUsageFetcher.fetchUsage(
        key, includePaygBalance: false, transport: stub, now: now
      ).usage.toUsageSnapshot()
    case "llmproxy":
      return try LLMProxyUsageFetcher._parseSnapshotForTesting(first, updatedAt: now)
        .toUsageSnapshot()
    case "litellm":
      return try await LiteLLMUsageFetcher.fetchUsage(
        apiKey: key, baseURL: proxy, transport: stub, updatedAt: now
      ).toUsageSnapshot()
    case "chutes": return try ChutesUsageParser.parse(data: first, now: now).toUsageSnapshot()
    case "opencode-zen":
      return try OpenCodeUsageFetcher.parseSubscription(
        text: String(decoding: first, as: UTF8.self), now: now
      ).toUsageSnapshot()
    case "windsurf": return try WindsurfPlanStatusProtoCodec.decodeResponse(first).toUsageSnapshot()
    case "amp":
      return try AmpUsageFetcher.parseUsageAPIResponse(first, now: now).toUsageSnapshot(now: now)
    case "zed":
      return try ZedUsageSnapshot(response: ZedStatusProbe.parseResponse(first), updatedAt: now)
        .toUsageSnapshot()
    case "codebuff":
      return try await CodebuffUsageFetcher._fetchUsageForTesting(
        apiKey: key, environment: [:], transport: stub, subscriptionGrace: .seconds(1)
      ).toUsageSnapshot()
    case "kilo": return try KiloUsageFetcher._parseSnapshotForTesting(first).toUsageSnapshot()
    case "warp": return try WarpUsageFetcher._parseResponseForTesting(first).toUsageSnapshot()
    default: throw Invalid.unknown
    }
  }
}

@main struct Reference {
  static func main() async throws {
    guard URLProtocol.registerClass(FixtureProtocol.self) else { throw Invalid.fixture }
    defer { URLProtocol.unregisterClass(FixtureProtocol.self) }
    let directory = URL(fileURLWithPath: CommandLine.arguments[1])
    let xml = try Data(contentsOf: directory.appendingPathComponent("jetbrains.xml"))
    let jet = try JetBrainsStatusProbe.parseXMLData(xml, detectedIDE: nil).toUsageSnapshot()
    guard jet.primary?.usedPercent == 25 else { throw Invalid.mismatch }
    let catalog =
      try JSONSerialization.jsonObject(
        with: Data(contentsOf: URL(fileURLWithPath: CommandLine.arguments[2]))) as! [Object]
    let ids = Set(catalog.compactMap { $0["id"] as? String })
    let aliases = [
      "antigravity": "gemini", "gemini": "gemini-cli", "opencodego": "opencode",
      "opencode": "opencode-zen", "zai": "glm",
    ]
    let mapped = Set(
      ProviderDescriptorRegistry.all.map { aliases[$0.id.rawValue] ?? $0.id.rawValue })
    guard ids.count == 70, mapped == ids.subtracting(["ollama-local"]) else {
      throw Invalid.mismatch
    }
    let dedicated: Set<String> = [
      "codex", "claude", "copilot", "cursor", "grok", "opencode", "commandcode", "glm", "ollama",
      "gemini",
    ]
    let scripted: Set<String> = [
      "t3chat", "xai", "sub2api", "venice", "openai", "manus", "crof", "clawrouter", "deepgram",
      "qoder", "clinepass", "synthetic", "perplexity", "openrouter", "poe",
    ]
    let native = mapped.subtracting(dedicated).subtracting(scripted)
    guard native.count == 44 else { throw Invalid.mismatch }
    let names = [
      "tools", "billing", "editors", "allowances", "token_plans", "subscriptions", "statements",
      "cloud",
    ]
    var checked: Set<String> = ["jetbrains"]
    var errors = [String]()
    for name in names {
      let file = directory.appendingPathComponent(name + ".json")
      let data = try Data(contentsOf: file)
      for raw in try JSONSerialization.jsonObject(with: data) as! [Object] {
        let f = try Fixture(raw)
        guard native.contains(f.id), checked.insert(f.id).inserted else { continue }
        do { try await f.verify() } catch { errors.append(f.id) }
      }
    }
    errors.append(contentsOf: native.subtracting(checked))
    if !errors.isEmpty {
      FileHandle.standardError.write(
        Data(
          ("Unmatched native fixture IDs " + errors.sorted().joined(separator: ", ") + "\n").utf8))
      exit(1)
    }
    print(
      "PASS: 44 native Mac extensions match shared Rust readings, including 69 legacy ID mappings.")
  }
}
