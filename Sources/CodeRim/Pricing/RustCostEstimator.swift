#if CODERIM_RUST_ACCOUNTING
import CCodeRimApplePricing
import CodeRimUsageCore
import Foundation

enum RustCostEstimator {
    static func estimate(_ samples: [ModelTokenUsageSample], catalog: PricingCatalog,
                         basis: CostPricingBasis, normalizeMissing: (String) -> String) -> CostEstimate {
        func unavailable(_ coverage: CostCoverage) -> CostEstimate {
            CostEstimate(amountUSD: nil, breakdown: nil, coverage: coverage, pricingBasis: basis)
        }

        var total = cr_price_breakdown(uncached_input: 0, cached_input: 0, written_input: 0, output: 0)
        var missing = Set<String>()
        var incomplete = Set<String>()
        var preparedByModel = [String: cr_prepared_rates]()
        for sample in samples {
            let rates: cr_prepared_rates
            if let price = catalog.pricing(for: sample.modelID) {
                if let cached = preparedByModel[price.modelID] {
                    rates = cached
                } else {
                    rates = prepare(price)
                    preparedByModel[price.modelID] = rates
                }
            } else {
                rates = cr_prepared_rates()
            }
            let result = cr_apple_price_sample(pack(sample.usage), pack(sample.highContextUsage),
                                              sample.hasUnknownPricingContext ? 1 : 0, rates, total) {
                Decimal($0)
            }
            switch result.status {
            case 0: total = result.accumulated
            case 1: return unavailable(.invalidTokenUsage)
            case 2: missing.insert(normalizeMissing(sample.modelID))
            case 3: incomplete.insert(normalizeMissing(sample.modelID))
            default: preconditionFailure("Unexpected Rust pricing status")
            }
        }
        if !missing.isEmpty { return unavailable(.unavailable(missingModelIDs: missing.sorted())) }
        if !incomplete.isEmpty { return unavailable(.incompleteMetadata(modelIDs: incomplete.sorted())) }

        let breakdown = CostBreakdown(uncachedInputUSD: total.uncached_input, cachedInputUSD: total.cached_input,
                                      cacheWriteInputUSD: total.written_input, outputUSD: total.output)
        return CostEstimate(amountUSD: cr_apple_price_total(total), breakdown: breakdown, coverage: .complete, pricingBasis: basis)
    }

    // One chart can contain the same model in its total and every daily bucket.
    // This immutable-catalog cache is local to that rendering operation.
    struct DisplayRates {
        private var byModel: [String: cr_prepared_rates] = [:]

        mutating func add(modelID: String, usage: TokenUsage, high: TokenUsage, unknownContext: Bool,
                          to subtotal: inout Decimal) -> Bool {
            let rates: cr_prepared_rates
            if let prepared = byModel[modelID] {
                rates = prepared
            } else {
                guard let price = PricingCatalog.current.pricing(for: modelID) else { return false }
                rates = RustCostEstimator.prepare(price)
                if byModel.count < 256 { byModel[modelID] = rates }
            }
            let result = cr_apple_add_display_price(RustCostEstimator.pack(usage), RustCostEstimator.pack(high),
                                                    unknownContext ? 1 : 0, rates, subtotal) { Decimal($0) }
            guard result.available == 1 else { return false }
            subtotal = result.amount
            return true
        }
    }

    @MainActor private static var historyPrices: [String: cr_prepared_rates] = [:]

    @MainActor private static func historyPrice(_ id: String) -> cr_prepared_rates? {
        if let rate = historyPrices[id] { return rate }
        guard let pricing = PricingCatalog.current.pricing(for: id) else { return nil }
        if let rate = historyPrices[pricing.modelID] { return rate }
        let rate = prepare(pricing)
        // Only canonical entries from the immutable bundled catalog are retained.
        historyPrices[pricing.modelID] = rate
        return rate
    }

    /// The first group contains range totals. Daily prices use the identities
    /// excluded from that total, even when a single day could price them.
    @MainActor static func history(_ snapshot: AnalyticsSnapshot) -> [cr_companion_history_summary]? {
        // Bound the temporary packed model table to 3.25 MiB. Large synthetic or
        // restored histories use the ordinary streaming price calculation.
        let maximumRows = 32_768
        var rowCount = snapshot.models.count
        guard rowCount <= maximumRows else { return nil }
        for bucket in snapshot.buckets {
            guard bucket.models.count <= maximumRows - rowCount else { return nil }
            rowCount += bucket.models.count
        }
        struct Model {
            let identity: Int
            let price: Int
        }
        var known: [String: Model] = [:]
        var rates: [cr_prepared_rates] = []
        func model(_ id: String) -> Model {
            if let found = known[id] { return found }
            let price = historyPrice(id)
            let entry = Model(identity: known.count, price: price == nil ? -1 : rates.count)
            known[id] = entry
            if let price { rates.append(price) }
            return entry
        }

        var rows: [cr_companion_history_model] = []
        rows.reserveCapacity(rowCount)
        var groups: [Int] = []
        groups.reserveCapacity(snapshot.buckets.count + 1)
        func append(_ source: [ModelUsageSummary]) {
            groups.append(source.count)
            for row in source {
                let key = model(row.id)
                let price = row.modelID == nil ? model("unknown").price : key.price
                rows.append(cr_companion_history_model(
                    usage: pack(row.usage), high: pack(row.highContextUsage),
                    unknown_context: row.hasUnknownPricingContext ? 1 : 0,
                    identity: key.identity, price: price))
            }
        }
        append(snapshot.models)
        for bucket in snapshot.buckets { append(bucket.models) }
        var summaries = [cr_companion_history_summary](repeating: .init(), count: groups.count)
        guard cr_apple_companion_history(rows, rows.count, groups, groups.count, rates, rates.count,
                                         &summaries, { Decimal($0) }) == 1 else { return nil }
        return summaries
    }


    private static func prepare(_ price: ModelPricing) -> cr_prepared_rates {
        let rates = cr_pricing_rates(
            input: price.inputUSDPerMillionTokens, cached: price.cachedInputUSDPerMillionTokens,
            output: price.outputUSDPerMillionTokens, write_multiplier: price.cacheWriteInputMultiplier ?? 1,
            high_input_multiplier: price.highContextInputMultiplier ?? 1,
            high_output_multiplier: price.highContextOutputMultiplier ?? 1,
            has_write_multiplier: price.cacheWriteInputMultiplier == nil ? 0 : 1,
            has_high_input_multiplier: price.highContextInputMultiplier == nil ? 0 : 1
        )
        return cr_apple_prepare_rates(rates) { Decimal($0) }
    }

    private static func pack(_ usage: TokenUsage) -> cr_usage {
        cr_usage(input: usage.inputTokens, cached: usage.cachedInputTokens, output: usage.outputTokens,
                 written: usage.cacheWriteInputTokens ?? 0, has_written: usage.cacheWriteInputTokens == nil ? 0 : 1)
    }
}
#endif
