//! Apple prices and totals use NSDecimal across the entire calculation. The
//! Swift caller supplies its normal Int64 -> Decimal initializer. Foundation
//! owns rounding, overflow and the precision of every intermediate operation.
use super::RawUsage;
use coderim_usage_core::TokenUsage;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct AppleDecimal([std::mem::MaybeUninit<u32>; 5]);
impl Default for AppleDecimal {
    fn default() -> Self {
        Self([std::mem::MaybeUninit::new(0); 5])
    }
}
const _: () =
    assert!(std::mem::size_of::<AppleDecimal>() == 20 && std::mem::align_of::<AppleDecimal>() == 4);

#[link(name = "Foundation", kind = "framework")]
unsafe extern "C" {
    fn NSDecimalMultiply(
        result: *mut AppleDecimal,
        lhs: *const AppleDecimal,
        rhs: *const AppleDecimal,
        mode: usize,
    ) -> usize;
    fn NSDecimalDivide(
        result: *mut AppleDecimal,
        lhs: *const AppleDecimal,
        rhs: *const AppleDecimal,
        mode: usize,
    ) -> usize;
    fn NSDecimalAdd(
        result: *mut AppleDecimal,
        lhs: *const AppleDecimal,
        rhs: *const AppleDecimal,
        mode: usize,
    ) -> usize;
}
impl AppleDecimal {
    fn apply(
        self,
        other: Self,
        op: unsafe extern "C" fn(*mut Self, *const Self, *const Self, usize) -> usize,
    ) -> Self {
        let mut value = Self::default();
        // SAFETY: all pointers are live, correctly aligned native NSDecimal
        // values. NSRoundPlain is zero. The source operators use the resulting
        // value (including NaN on overflow), independently of calculation status.
        unsafe { op(&mut value, &self, &other, 0) };
        value
    }
    fn times(self, rhs: Self) -> Self {
        self.apply(rhs, NSDecimalMultiply)
    }
    fn plus(self, rhs: Self) -> Self {
        self.apply(rhs, NSDecimalAdd)
    }
    fn over(self, rhs: Self) -> Self {
        self.apply(rhs, NSDecimalDivide)
    }
}

#[repr(C)]
pub struct Rates {
    input: AppleDecimal,
    cached: AppleDecimal,
    output: AppleDecimal,
    write_multiplier: AppleDecimal,
    high_input_multiplier: AppleDecimal,
    high_output_multiplier: AppleDecimal,
    has_write_multiplier: i64,
    has_high_input_multiplier: i64,
}
type MakeDecimal = extern "C" fn(i64) -> AppleDecimal;
#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Breakdown {
    uncached_input: AppleDecimal,
    cached_input: AppleDecimal,
    written_input: AppleDecimal,
    output: AppleDecimal,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PreparedRates {
    standard: Breakdown,
    high: Breakdown,
    million: AppleDecimal,
    present: i64,
    has_write_multiplier: i64,
    has_high_input_multiplier: i64,
}
#[unsafe(no_mangle)]
pub extern "C" fn cr_apple_prepare_rates(raw: Rates, decimal: MakeDecimal) -> PreparedRates {
    let rate_set = |input_multiplier, output_multiplier| Breakdown {
        uncached_input: raw.input.times(input_multiplier),
        cached_input: raw.cached.times(input_multiplier),
        written_input: raw
            .input
            .times(raw.write_multiplier)
            .times(input_multiplier),
        output: raw.output.times(output_multiplier),
    };
    let one = decimal(1);
    PreparedRates {
        standard: rate_set(one, one),
        high: rate_set(raw.high_input_multiplier, raw.high_output_multiplier),
        million: decimal(1_000_000),
        present: 1,
        has_write_multiplier: raw.has_write_multiplier,
        has_high_input_multiplier: raw.has_high_input_multiplier,
    }
}
impl Breakdown {
    fn accumulate(
        &mut self,
        usage: TokenUsage,
        price: &Breakdown,
        million: AppleDecimal,
        decimal: MakeDecimal,
    ) {
        let scaled = |count, rate| decimal(count).times(rate).over(million);
        let written = usage.written.unwrap_or(0);
        // Independent high-context counters can leave a signed residual.
        let uncached = usage.input - usage.cached - written;
        self.uncached_input = self
            .uncached_input
            .plus(scaled(uncached, price.uncached_input));
        self.cached_input = self
            .cached_input
            .plus(scaled(usage.cached, price.cached_input));
        self.written_input = self
            .written_input
            .plus(scaled(written, price.written_input));
        self.output = self.output.plus(scaled(usage.output, price.output));
    }
}
#[repr(C)]
pub struct PriceResult {
    status: i64,
    accumulated: Breakdown,
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_apple_price_sample(
    total: RawUsage,
    high: RawUsage,
    unknown_context: i64,
    rates: PreparedRates,
    mut accumulated: Breakdown,
    decimal: MakeDecimal,
) -> PriceResult {
    let total = TokenUsage::from(total);
    let high = TokenUsage::from(high);
    let status = if !total.is_valid()
        || !high.is_valid()
        || (!high.is_zero() && !total.component_wise_at_least(high))
    {
        1
    } else if rates.present == 0 {
        2
    } else if (rates.has_write_multiplier != 0 && total.written.is_none() && total.input > 0)
        || (rates.has_high_input_multiplier != 0 && unknown_context != 0)
    {
        3
    } else {
        accumulated.accumulate(
            total.subtract_floor_at_zero(high),
            &rates.standard,
            rates.million,
            decimal,
        );
        accumulated.accumulate(high, &rates.high, rates.million, decimal);
        0
    };
    PriceResult {
        status,
        accumulated,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_apple_price_total(value: Breakdown) -> AppleDecimal {
    value
        .uncached_input
        .plus(value.cached_input)
        .plus(value.written_input)
        .plus(value.output)
}

// Display subtotals retain each independently priceable model. Unlike the billing
// estimate they do not discard a priced subtotal when another model is excluded.
#[repr(C)]
pub struct DisplaySubtotal {
    available: i64,
    amount: AppleDecimal,
}

#[unsafe(no_mangle)]
pub extern "C" fn cr_apple_add_display_price(
    total: RawUsage,
    high: RawUsage,
    unknown_context: i64,
    rates: PreparedRates,
    subtotal: AppleDecimal,
    decimal: MakeDecimal,
) -> DisplaySubtotal {
    let sample = cr_apple_price_sample(
        total,
        high,
        unknown_context,
        rates,
        Breakdown::default(),
        decimal,
    );
    if sample.status != 0 {
        return DisplaySubtotal {
            available: 0,
            amount: subtotal,
        };
    }
    DisplaySubtotal {
        available: 1,
        amount: subtotal.plus(cr_apple_price_total(sample.accumulated)),
    }
}

#[repr(C)]
pub struct HistoryModel {
    usage: RawUsage,
    high: RawUsage,
    unknown_context: i64,
    identity: usize,
    price: isize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct HistorySummary {
    tokens: i64,
    amount: AppleDecimal,
    available: u8,
    partial: u8,
}

unsafe fn history_slice<'a, T>(data: *const T, count: usize) -> Option<&'a [T]> {
    if count == 0 {
        Some(&[])
    } else if data.is_null() || count > isize::MAX as usize / std::mem::size_of::<T>() {
        None
    } else {
        Some(unsafe { std::slice::from_raw_parts(data, count) })
    }
}

fn token_sum(left: i64, right: i64) -> i64 {
    // The released Swift TokenUsage uses Int64.max on either overflow direction.
    left.checked_add(right).unwrap_or(i64::MAX)
}

/// # Safety
/// All arrays lend their specified lengths for this synchronous call. Output
/// holds one distinct writable summary per group, with the whole-range group
/// first. A price of -1 represents a model without a catalog entry.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_apple_companion_history(
    models: *const HistoryModel,
    model_count: usize,
    groups: *const usize,
    group_count: usize,
    rates: *const PreparedRates,
    rate_count: usize,
    output: *mut HistorySummary,
    decimal: Option<MakeDecimal>,
) -> u8 {
    let Some(decimal) = decimal else { return 0 };
    if group_count == 0
        || output.is_null()
        || group_count > isize::MAX as usize / std::mem::size_of::<HistorySummary>()
    {
        return 0;
    }
    let Some(groups) = (unsafe { history_slice(groups, group_count) }) else {
        return 0;
    };
    let Some(rates) = (unsafe { history_slice(rates, rate_count) }) else {
        return 0;
    };
    let Some(models) = (unsafe { history_slice(models, model_count) }) else {
        return 0;
    };
    if groups.iter().try_fold(0usize, |a, &n| a.checked_add(n)) != Some(model_count)
        || models
            .iter()
            .any(|m| m.price != -1 && (m.price as usize) >= rate_count)
    {
        return 0;
    }
    let output = unsafe { std::slice::from_raw_parts_mut(output, group_count) };
    let mut excluded = std::collections::HashSet::new();
    let zero = decimal(0);
    let mut remaining = models;
    for (group, (&count, result)) in groups.iter().zip(output).enumerate() {
        let (rows, tail) = remaining.split_at(count);
        remaining = tail;
        let (mut input, mut generated) = (0, 0);
        let mut amount = zero;
        let mut partial = false;
        let mut priced = false;
        for m in rows {
            input = token_sum(input, m.usage.input);
            generated = token_sum(generated, m.usage.output);
            if TokenUsage::from(m.usage).is_zero() {
                continue;
            }
            if group != 0 && excluded.contains(&m.identity) {
                partial = true;
                continue;
            }
            if let Some(rate) = rates.get(m.price as usize) {
                let price = cr_apple_add_display_price(
                    m.usage,
                    m.high,
                    m.unknown_context,
                    *rate,
                    amount,
                    decimal,
                );
                if price.available != 0 {
                    amount = price.amount;
                    priced = true;
                    continue;
                }
            }
            partial = true;
            if group == 0 {
                excluded.insert(m.identity);
            }
        }
        *result = HistorySummary {
            tokens: token_sum(input, generated),
            amount,
            partial: u8::from(partial),
            available: u8::from(priced || !partial),
        };
    }
    1
}
