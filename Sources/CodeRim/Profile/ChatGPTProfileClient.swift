import CodeRimUsageCore
import Foundation
#if CODERIM_RUST_ACCOUNTING
import CCodeRimAccounting
#endif

struct ChatGPTProfileClient: Sendable {
    static let endpoint = URL(string: "https://chatgpt.com/backend-api/wham/profiles/me")!
    static let maximumResponseSize = 1_024 * 1_024

    private let credentialLoader: ProfileCredentialLoading
    private let requestLoader: ProfileRequestLoading

    init(
        credentialLoader: @escaping ProfileCredentialLoading = {
            #if CODERIM_RUST_ACCOUNTING
            try CodeRimAccountSelection.profileCredential()
            #else
            try CodexAuthCredentialLoader().load()
            #endif
        },
        requestLoader: @escaping ProfileRequestLoading = { request in
            try await BoundedProfileRequestLoader(maximumSize: Self.maximumResponseSize)
                .load(request)
        }
    ) {
        self.credentialLoader = credentialLoader
        self.requestLoader = requestLoader
    }

    func fetch(
        now: Date = Date(),
        calendar: Calendar = .current,
        weekStart: WeekStart = .monday
    ) async throws -> ProfileUsageSnapshot {
        let credential = try credentialLoader()
        let request = try makeRequest(credential: credential)

        let loaded: ProfileHTTPResponse
        do {
            loaded = try await requestLoader(request)
        } catch let error as ProfileUsageError {
            throw error
        } catch is CancellationError {
            throw CancellationError()
        } catch {
            throw ProfileUsageError.transportFailure
        }

        guard loaded.data.count <= Self.maximumResponseSize else {
            throw ProfileUsageError.responseTooLarge
        }
        guard loaded.response.url == Self.endpoint else {
            throw ProfileUsageError.invalidHTTPResponse
        }
        if loaded.response.statusCode == 401 || loaded.response.statusCode == 403 {
            throw ProfileUsageError.invalidCredentials
        }
        guard loaded.response.statusCode == 200 else {
            throw ProfileUsageError.invalidHTTPResponse
        }

        var snapshot = try ProfileResponseDecoder.decode(
            loaded.data,
            now: now,
            calendar: calendar,
            weekStart: weekStart
        )
        // A login changed outside CodeRim must not attach an old response to the new account.
        let currentCredential = try credentialLoader()
        guard currentCredential.accountID == credential.accountID,
              currentCredential.accountKey == credential.accountKey,
              credential.accountKey != nil || currentCredential.accessToken == credential.accessToken else {
            throw ProfileUsageError.invalidCredentials
        }
        snapshot.accountKey = credential.accountKey
        return snapshot
    }

    func makeRequest(credential: ProfileCredential) throws -> URLRequest {
        guard CodexAuthCredentialLoader.isValidHeaderValue(
            credential.accessToken,
            maximumUTF8Length: CodexAuthCredentialLoader.maximumAccessTokenLength
        ), CodexAuthCredentialLoader.isValidHeaderValue(
            credential.accountID,
            maximumUTF8Length: CodexAuthCredentialLoader.maximumAccountIDLength
        ) else {
            throw ProfileUsageError.invalidCredentials
        }

        var request = URLRequest(
            url: Self.endpoint,
            cachePolicy: .reloadIgnoringLocalAndRemoteCacheData,
            timeoutInterval: 20
        )
        request.httpMethod = "GET"
        request.httpShouldHandleCookies = false
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue("no-store", forHTTPHeaderField: "Cache-Control")
        request.setValue("no-cache", forHTTPHeaderField: "Pragma")
        request.setValue("Bearer \(credential.accessToken)", forHTTPHeaderField: "Authorization")
        request.setValue(credential.accountID, forHTTPHeaderField: "ChatGPT-Account-ID")
        request.setValue("CodeRim/1", forHTTPHeaderField: "User-Agent")
        return request
    }
}

private enum ProfileResponseDecoder {
    static func decode(
        _ data: Data,
        now: Date,
        calendar baseCalendar: Calendar,
        weekStart: WeekStart
    ) throws -> ProfileUsageSnapshot {
        var calendar = Calendar(identifier: .gregorian)
        calendar.locale = baseCalendar.locale
        calendar.timeZone = baseCalendar.timeZone
        calendar.firstWeekday = weekStart.rawValue
        let currentDay = calendar.startOfDay(for: now)
        let currentWeek = calendar.dateInterval(of: .weekOfYear, for: currentDay)
        let currentMonth = calendar.dateInterval(of: .month, for: currentDay)
        guard let currentWeek, let currentMonth else {
            throw ProfileUsageError.invalidResponse
        }

        let response: ProfileResponseDTO
        do {
            response = try JSONDecoder().decode(
                ProfileResponseDTO.self, from: data, configuration: (calendar, currentWeek, currentMonth)
            )
        } catch {
            throw ProfileUsageError.invalidResponse
        }

        #if CODERIM_RUST_ACCOUNTING
        let totals = response.totals
        let (today, week, month) = (totals.today, totals.week, totals.month)
        #else
        var seenDays = Set<ProfileDay>()
        var today: Int64 = 0
        var week: Int64 = 0
        var month: Int64 = 0

        for bucket in response.dailyUsageBuckets {
            guard bucket.tokens >= 0,
                  let day = ProfileDay(bucket.startDate),
                  day <= response.statsAsOfDay,
                  seenDays.insert(day).inserted,
                  let date = day.date(in: calendar)
            else {
                throw ProfileUsageError.invalidResponse
            }

            if day == response.statsAsOfDay {
                today = bucket.tokens
            }
            if date >= currentWeek.start, date < currentWeek.end {
                week = try checkedAdd(week, bucket.tokens)
            }
            if date >= currentMonth.start, date < currentMonth.end {
                month = try checkedAdd(month, bucket.tokens)
            }
        }
        #endif

        return ProfileUsageSnapshot(
            today: today,
            week: week,
            month: month,
            lifetime: response.lifetimeTokens,
            statsAsOf: response.statsAsOf,
            generatedAt: response.generatedAt
        )
    }

    #if !CODERIM_RUST_ACCOUNTING
    private static func checkedAdd(_ lhs: Int64, _ rhs: Int64) throws -> Int64 {
        let result = lhs.addingReportingOverflow(rhs)
        guard !result.overflow else { throw ProfileUsageError.invalidResponse }
        return result.partialValue
    }
    #endif
}

private struct ProfileDay: Hashable, Comparable, Sendable {
    let year: Int
    let month: Int
    let day: Int

    init?(_ value: String) {
        guard value.utf8.count == 10 else { return nil }
        var number = 0
        for (index, byte) in value.utf8.enumerated() {
            if index == 4 || index == 7 {
                guard byte == 45 else { return nil }
            } else {
                guard (48 ... 57).contains(byte) else { return nil }
                number = number * 10 + Int(byte - 48)
            }
        }
        year = number / 10_000
        month = number / 100 % 100
        day = number % 100
        // Every use also round-trips the components through the local calendar.
        // Preserve UTC validation around the historical Gregorian transition.
        guard year < 1600 else { return }
        var validationCalendar = Calendar(identifier: .gregorian)
        validationCalendar.timeZone = TimeZone(secondsFromGMT: 0)!
        let components = DateComponents(year: year, month: month, day: day)
        guard let date = validationCalendar.date(from: components) else { return nil }
        let roundTrip = validationCalendar.dateComponents([.year, .month, .day], from: date)
        guard roundTrip.year == year, roundTrip.month == month, roundTrip.day == day else {
            return nil
        }
    }

    func date(in calendar: Calendar) -> Date? {
        let components = DateComponents(
            calendar: calendar,
            timeZone: calendar.timeZone,
            year: year,
            month: month,
            day: day
        )
        guard let date = calendar.date(from: components) else { return nil }
        let roundTrip = calendar.dateComponents([.year, .month, .day], from: date)
        guard roundTrip.year == year, roundTrip.month == month, roundTrip.day == day else {
            return nil
        }
        return date
    }

    static func < (lhs: ProfileDay, rhs: ProfileDay) -> Bool {
        (lhs.year, lhs.month, lhs.day) < (rhs.year, rhs.month, rhs.day)
    }
}

private struct ProfileResponseDTO: DecodableWithConfiguration {
    let generatedAt: Date
    let statsAsOf: Date
    let lifetimeTokens: Int64
    #if CODERIM_RUST_ACCOUNTING
    let totals: cr_profile_totals
    #else
    let statsAsOfDay: ProfileDay
    let dailyUsageBuckets: [ProfileDailyBucketDTO]
    #endif

    private enum Keys: String, CodingKey { case metadata, stats }
    private enum StatsKeys: String, CodingKey {
        case lifetimeTokens = "lifetime_tokens"
        case dailyUsageBuckets = "daily_usage_buckets"
    }

    typealias DecodingConfiguration = (calendar: Calendar, week: DateInterval, month: DateInterval)

    init(from decoder: Decoder, configuration: DecodingConfiguration) throws {
        let calendar = configuration.calendar
        let root = try decoder.container(keyedBy: Keys.self)
        let metadata = try root.decode(ProfileMetadataDTO.self, forKey: .metadata)
        let stats = try root.nestedContainer(keyedBy: StatsKeys.self, forKey: .stats)
        lifetimeTokens = try stats.decode(Int64.self, forKey: .lifetimeTokens)
        guard lifetimeTokens >= 0,
              let generatedAt = Self.parseGeneratedAt(metadata.generatedAt),
              let day = ProfileDay(metadata.statsAsOf),
              let asOf = day.date(in: calendar) else {
            throw ProfileUsageError.invalidResponse
        }
        self.generatedAt = generatedAt
        statsAsOf = asOf
        #if CODERIM_RUST_ACCOUNTING
        // Decode directly into the one mutable buffer lent to Rust. No array of
        // date strings needs to remain alive alongside the normalized days.
        var buckets = try stats.nestedUnkeyedContainer(forKey: .dailyUsageBuckets)
        let bounds = try cr_profile_bounds(
            as_of: Self.seconds(asOf),
            week_start: Self.seconds(configuration.week.start),
            week_end: Self.seconds(configuration.week.end),
            month_start: Self.seconds(configuration.month.start),
            month_end: Self.seconds(configuration.month.end)
        )
        var rows = [cr_profile_bucket]()
        let count = buckets.count ?? 0
        let checkpoint = count >= 1_024 ? count / 2 : 0
        guard count <= 32_768 else { throw ProfileUsageError.invalidResponse }
        rows.reserveCapacity(count)
        while !buckets.isAtEnd {
            let bucket = try buckets.decode(ProfileDailyBucketDTO.self)
            // Stop decoding malformed runs early. Rust checks the entire set,
            // including duplicates separated by other dates.
            guard bucket.tokens >= 0, let date = ProfileDay(bucket.startDate)?.date(in: calendar),
                  date <= asOf else { throw ProfileUsageError.invalidResponse }
            let key = try Self.seconds(date)
            guard rows.last?.day != key else { throw ProfileUsageError.invalidResponse }
            rows.append(cr_profile_bucket(day: key, tokens: bucket.tokens))
            // Catch distant duplicates and overflow before decoding the second
            // half of a large history. Still check all days together at the end.
            if rows.count == checkpoint {
                _ = try Self.aggregate(&rows, bounds)
            }
        }
        totals = try Self.aggregate(&rows, bounds)
        #else
        statsAsOfDay = day
        dailyUsageBuckets = try stats.decode([ProfileDailyBucketDTO].self, forKey: .dailyUsageBuckets)
        #endif
    }

    private static func parseGeneratedAt(_ value: String) -> Date? {
        guard value == value.trimmingCharacters(in: .whitespacesAndNewlines) else { return nil }
        if let date = try? Date.ISO8601FormatStyle(includingFractionalSeconds: true).parse(value) {
            return date
        }
        return try? Date.ISO8601FormatStyle().parse(value)
    }

    #if CODERIM_RUST_ACCOUNTING
    private static func aggregate(_ rows: inout [cr_profile_bucket], _ bounds: cr_profile_bounds) throws -> cr_profile_totals {
        let totals = rows.withUnsafeMutableBufferPointer {
            cr_profile_usage_v1($0.baseAddress, $0.count, bounds)
        }
        guard totals.today >= 0 else { throw ProfileUsageError.invalidResponse }
        return totals
    }

    private static func seconds(_ date: Date) throws -> Int64 {
        guard let value = Int64(exactly: date.timeIntervalSinceReferenceDate) else {
            throw ProfileUsageError.invalidResponse
        }
        return value
    }
    #endif
}

private struct ProfileDailyBucketDTO: Decodable {
    let startDate: String
    let tokens: Int64

    private enum CodingKeys: String, CodingKey {
        case startDate = "start_date"
        case tokens
    }
}

private struct ProfileMetadataDTO: Decodable {
    let generatedAt: String
    let statsAsOf: String

    private enum CodingKeys: String, CodingKey {
        case generatedAt = "generated_at"
        case statsAsOf = "stats_as_of"
        case statsError = "stats_error"
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        generatedAt = try container.decode(String.self, forKey: .generatedAt)
        statsAsOf = try container.decode(String.self, forKey: .statsAsOf)
        guard container.contains(.statsError), try container.decodeNil(forKey: .statsError) else {
            throw DecodingError.dataCorruptedError(
                forKey: .statsError,
                in: container,
                debugDescription: "Profile statistics are unavailable"
            )
        }
    }
}

private final class BoundedProfileRequestLoader: NSObject, URLSessionDataDelegate, @unchecked Sendable {
    private let maximumSize: Int
    private let lock = NSLock()
    private var continuation: CheckedContinuation<ProfileHTTPResponse, any Error>?
    private var response: HTTPURLResponse?
    private var receivedData = Data()
    private var session: URLSession?
    private var task: URLSessionDataTask?
    private var completed = false
    private var cancelled = false

    init(maximumSize: Int) {
        self.maximumSize = maximumSize
    }

    func load(_ request: URLRequest) async throws -> ProfileHTTPResponse {
        try await withTaskCancellationHandler {
            try await withCheckedThrowingContinuation { continuation in
                let configuration = URLSessionConfiguration.ephemeral
                configuration.requestCachePolicy = .reloadIgnoringLocalAndRemoteCacheData
                configuration.urlCache = nil
                configuration.httpCookieStorage = nil
                configuration.httpShouldSetCookies = false
                configuration.urlCredentialStorage = nil
                configuration.timeoutIntervalForRequest = 20
                configuration.timeoutIntervalForResource = 30

                let session = URLSession(
                    configuration: configuration,
                    delegate: self,
                    delegateQueue: nil
                )
                let task = session.dataTask(with: request)

                lock.lock()
                if cancelled {
                    completed = true
                    lock.unlock()
                    session.invalidateAndCancel()
                    continuation.resume(throwing: CancellationError())
                    return
                }
                self.continuation = continuation
                self.session = session
                self.task = task
                lock.unlock()
                task.resume()
            }
        } onCancel: {
            self.cancel()
        }
    }

    func urlSession(
        _: URLSession,
        task: URLSessionTask,
        willPerformHTTPRedirection _: HTTPURLResponse,
        newRequest _: URLRequest,
        completionHandler: @escaping (URLRequest?) -> Void
    ) {
        completionHandler(nil)
        finish(.failure(ProfileUsageError.redirectRejected))
        task.cancel()
    }

    func urlSession(
        _: URLSession,
        dataTask: URLSessionDataTask,
        didReceive response: URLResponse,
        completionHandler: @escaping (URLSession.ResponseDisposition) -> Void
    ) {
        guard let httpResponse = response as? HTTPURLResponse else {
            completionHandler(.cancel)
            finish(.failure(ProfileUsageError.invalidHTTPResponse))
            dataTask.cancel()
            return
        }
        if response.expectedContentLength > Int64(maximumSize) {
            completionHandler(.cancel)
            finish(.failure(ProfileUsageError.responseTooLarge))
            dataTask.cancel()
            return
        }

        lock.lock()
        self.response = httpResponse
        lock.unlock()
        completionHandler(.allow)
    }

    func urlSession(_: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
        lock.lock()
        let wouldExceedLimit = data.count > maximumSize - receivedData.count
        if !wouldExceedLimit {
            receivedData.append(data)
        }
        lock.unlock()

        if wouldExceedLimit {
            finish(.failure(ProfileUsageError.responseTooLarge))
            dataTask.cancel()
        }
    }

    func urlSession(
        _: URLSession,
        task _: URLSessionTask,
        didCompleteWithError error: (any Error)?
    ) {
        if error != nil {
            finish(.failure(ProfileUsageError.transportFailure))
            return
        }

        lock.lock()
        let response = self.response
        let data = receivedData
        lock.unlock()
        guard let response else {
            finish(.failure(ProfileUsageError.invalidHTTPResponse))
            return
        }
        finish(.success(ProfileHTTPResponse(data: data, response: response)))
    }

    private func cancel() {
        lock.lock()
        cancelled = true
        let task = self.task
        lock.unlock()
        finish(.failure(CancellationError()))
        task?.cancel()
    }

    private func finish(_ result: Result<ProfileHTTPResponse, any Error>) {
        lock.lock()
        guard !completed else {
            lock.unlock()
            return
        }
        completed = true
        let continuation = self.continuation
        self.continuation = nil
        let session = self.session
        self.session = nil
        self.task = nil
        lock.unlock()

        session?.invalidateAndCancel()
        continuation?.resume(with: result)
    }
}
