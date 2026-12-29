//! Versioned offline catalog, derived from CodeRim 2.1.41.
pub const VERSION: &str = "2026-09-14";

use crate::Usage;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub const HIGH_CONTEXT_THRESHOLD: i64 = 272_000;
/// Thousandths of a dollar per million tokens = nanodollars per token.
#[derive(Clone, Copy)]
struct Price {
    input: i128,
    cached: i128,
    output: i128,
    write_premium: bool,
    context_premium: bool,
}

fn price(model: &str) -> Option<Price> {
    let (input, cached, output, write_premium, context_premium) = match model {
        "gpt-6-astra" => (10_000, 1_000, 50_000, true, true),
        "gpt-5.6-sol" | "gpt-5.6" => (4_000, 400, 20_000, true, true),
        "gpt-5.6-terra" => (2_000, 200, 12_000, true, true),
        "gpt-5.6-luna" => (200, 20, 1_200, true, true),
        "gpt-5.5" => (5_000, 500, 30_000, false, true),
        "gpt-5.4" => (2_500, 250, 15_000, false, true),
        "gpt-5.4-mini" => (750, 75, 4_500, false, false),
        "gpt-5.3-codex" => (1_750, 175, 14_000, false, false),
        _ => return None,
    };
    Some(Price {
        input,
        cached,
        output,
        write_premium,
        context_premium,
    })
}

#[derive(Default, Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Breakdown {
    pub input: i128,
    pub cached: i128,
    pub written: i128,
    pub output: i128,
}

impl Breakdown {
    pub fn nanos(self) -> i128 {
        self.input + self.cached + self.written + self.output
    }
    fn add(&mut self, other: Self) {
        self.input += other.input;
        self.cached += other.cached;
        self.written += other.written;
        self.output += other.output;
    }
}

impl Price {
    fn estimate(self, u: Usage, context: Option<bool>) -> Option<Breakdown> {
        if !u.is_valid()
            || (self.write_premium && u.cache_write.is_none() && u.input > 0)
            || (self.context_premium && context.is_none() && u.input > HIGH_CONTEXT_THRESHOLD)
        {
            return None;
        }
        let high = self.context_premium && context == Some(true);
        let input_factor = if high { 2 } else { 1 };
        let write = u.cache_write.unwrap_or_default();
        Some(Breakdown {
            input: i128::from(u.input - u.cached - write) * self.input * input_factor,
            cached: i128::from(u.cached) * self.cached * input_factor,
            written: i128::from(write)
                * self.input
                * input_factor
                * if self.write_premium { 5 } else { 4 }
                / 4,
            output: i128::from(u.output) * self.output * if high { 3 } else { 2 } / 2,
        })
    }
}

#[derive(Clone, Debug, Default)]
struct Model {
    tokens: i64,
    cost: Breakdown,
    incomplete: bool,
}

/// Coverage is model-wide within a selected interval. If a request is
/// unpriceable its model is excluded, while other models remain visible.
#[derive(Debug, Clone, Default)]
pub struct Estimator(BTreeMap<String, Model>);

#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Estimate {
    pub subtotal: Option<Breakdown>,
    pub excluded_tokens: i64,
    pub excluded_models: Vec<String>,
}

impl Estimator {
    pub fn observe(&mut self, model: Option<&str>, usage: Usage, high: Option<bool>) {
        if usage.is_valid() && usage.total() == 0 {
            return;
        }
        let name = model
            .map(str::trim)
            .filter(|s| !s.is_empty() && s.len() <= 256 && !s.chars().any(char::is_control))
            .unwrap_or("unknown");
        let lowercase;
        let name = if name.as_bytes().iter().any(u8::is_ascii_uppercase) {
            lowercase = name.to_ascii_lowercase();
            &lowercase
        } else {
            name
        };
        let cost = price(name).and_then(|p| p.estimate(usage, high));
        let group = match self.0.get_mut(name) {
            Some(group) => group,
            None => self.0.entry(name.to_owned()).or_default(),
        };
        group.tokens = group.tokens.saturating_add(usage.total().max(0));
        match cost {
            Some(cost) => group.cost.add(cost),
            None => group.incomplete = true,
        }
    }
    pub fn finish(self) -> Estimate {
        self.finish_excluding(&[])
    }

    /// Apply the enclosing interval's coverage to a chart bucket. An
    /// incomplete model must not reappear in a day with better metadata.
    pub fn finish_with_coverage(self, scope: &Estimate) -> Estimate {
        self.finish_excluding(&scope.excluded_models)
    }

    fn finish_excluding(self, excluded: &[String]) -> Estimate {
        let mut cost = Breakdown::default();
        let mut excluded_tokens = 0_i64;
        let mut excluded_models = Vec::new();
        let mut available = self.0.is_empty();
        for (name, group) in self.0 {
            if group.incomplete || excluded.binary_search(&name).is_ok() {
                excluded_tokens = excluded_tokens.saturating_add(group.tokens);
                excluded_models.push(name);
            } else {
                cost.add(group.cost);
                available = true;
            }
        }
        Estimate {
            subtotal: available.then_some(cost),
            excluded_tokens,
            excluded_models,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn legacy_catalog_matches() {
        let catalog: Vec<serde_json::Value> = serde_json::from_str(include_str!(
            "../../../../Windows/src/CodeRim.Core/Resources/pricing.json"
        ))
        .unwrap();
        assert_eq!(catalog.len(), 8);
        for row in catalog {
            let p = price(row["model"].as_str().unwrap()).unwrap();
            for (rate, key) in [
                (p.input, "inputUSDPerMillionTokens"),
                (p.cached, "cachedInputUSDPerMillionTokens"),
                (p.output, "outputUSDPerMillionTokens"),
            ] {
                assert_eq!(rate as f64, row[key].as_f64().unwrap() * 1000.0);
            }
            assert_eq!(
                row["cacheWriteInputMultiplier"].as_f64(),
                p.write_premium.then_some(1.25)
            );
            assert_eq!(
                row["highContextInputMultiplier"].as_f64(),
                p.context_premium.then_some(2.0)
            );
            assert_eq!(
                row["highContextOutputMultiplier"].as_f64(),
                p.context_premium.then_some(1.5)
            );
        }
    }
    #[test]
    fn swift_decimal_breakdowns_match_exactly() {
        // CostEstimator.swift + PricingCatalog.swift (2.1.41), 2026-01-15 UTC.
        // Values are USD * 10^9 in uncached/read/write/output order.
        assert_eq!(VERSION, "2026-09-14");
        let usage = Usage {
            input: 300_000,
            cached: 100_000,
            cache_write: Some(10_000),
            output: 100,
        };
        for (model, high, expected) in [
            (
                "gpt-5.3-codex",
                false,
                [332_500_000, 17_500_000, 17_500_000, 1_400_000],
            ),
            (
                "gpt-5.3-codex",
                true,
                [332_500_000, 17_500_000, 17_500_000, 1_400_000],
            ),
            (
                "gpt-5.4",
                false,
                [475_000_000, 25_000_000, 25_000_000, 1_500_000],
            ),
            (
                "gpt-5.4",
                true,
                [950_000_000, 50_000_000, 50_000_000, 2_250_000],
            ),
            (
                "gpt-5.4-mini",
                false,
                [142_500_000, 7_500_000, 7_500_000, 450_000],
            ),
            (
                "gpt-5.4-mini",
                true,
                [142_500_000, 7_500_000, 7_500_000, 450_000],
            ),
            (
                "gpt-5.5",
                false,
                [950_000_000, 50_000_000, 50_000_000, 3_000_000],
            ),
            (
                "gpt-5.5",
                true,
                [1_900_000_000, 100_000_000, 100_000_000, 4_500_000],
            ),
            (
                "gpt-5.6-luna",
                false,
                [38_000_000, 2_000_000, 2_500_000, 120_000],
            ),
            (
                "gpt-5.6-luna",
                true,
                [76_000_000, 4_000_000, 5_000_000, 180_000],
            ),
            (
                "gpt-5.6-sol",
                false,
                [760_000_000, 40_000_000, 50_000_000, 2_000_000],
            ),
            (
                "gpt-5.6-sol",
                true,
                [1_520_000_000, 80_000_000, 100_000_000, 3_000_000],
            ),
            (
                "gpt-5.6-terra",
                false,
                [380_000_000, 20_000_000, 25_000_000, 1_200_000],
            ),
            (
                "gpt-5.6-terra",
                true,
                [760_000_000, 40_000_000, 50_000_000, 1_800_000],
            ),
            (
                "gpt-6-astra",
                false,
                [1_900_000_000, 100_000_000, 125_000_000, 5_000_000],
            ),
            (
                "gpt-6-astra",
                true,
                [3_800_000_000, 200_000_000, 250_000_000, 7_500_000],
            ),
            (
                "gpt-5.6",
                false,
                [760_000_000, 40_000_000, 50_000_000, 2_000_000],
            ),
            (
                "gpt-5.6",
                true,
                [1_520_000_000, 80_000_000, 100_000_000, 3_000_000],
            ),
        ] {
            let mut estimator = Estimator::default();
            estimator.observe(Some(model), usage, Some(high));
            let cost = estimator.finish().subtotal.unwrap();
            assert_eq!(
                [cost.input, cost.cached, cost.written, cost.output],
                expected,
                "{model}, high={high}"
            );
        }
    }

    #[test]
    fn separate_cache_and_tiers_exactly() {
        let mut e = Estimator::default();
        e.observe(
            Some(" GPT-5.6 "),
            Usage {
                input: 100,
                cached: 40,
                cache_write: Some(10),
                output: 15,
            },
            Some(true),
        );
        e.observe(
            Some("unpriced"),
            Usage {
                input: 200,
                ..Usage::ZERO
            },
            None,
        );
        let result = e.finish();
        assert_eq!(
            result.subtotal,
            Some(Breakdown {
                input: 400_000,
                cached: 32_000,
                written: 100_000,
                output: 450_000
            })
        );
        assert_eq!(result.excluded_tokens, 200);
        assert_eq!(result.excluded_models, ["unpriced"]);
    }
    #[test]
    fn exact_threshold_output_only_and_unpriced_usage_remain_distinct() {
        assert_eq!(HIGH_CONTEXT_THRESHOLD, 272_000);
        let mut e = Estimator::default();
        e.observe(
            Some("gpt-5.5"),
            Usage {
                input: 272_000,
                ..Usage::ZERO
            },
            None,
        );
        e.observe(
            Some("gpt-6-astra"),
            Usage {
                output: 1,
                ..Usage::default()
            },
            None,
        );
        e.observe(
            Some("gpt-5.4-mini"),
            Usage {
                input: 272_001,
                ..Usage::default()
            },
            None,
        );
        e.observe(
            Some("claude-sonnet-4-6"),
            Usage {
                input: 1_200,
                ..Usage::ZERO
            },
            Some(false),
        );
        e.observe(
            None,
            Usage {
                input: 3,
                ..Usage::ZERO
            },
            None,
        );
        let known = e.finish();
        assert_eq!(known.subtotal.unwrap().nanos(), 1_564_050_750);
        assert_eq!(known.excluded_models, ["claude-sonnet-4-6", "unknown"]);
        assert_eq!(known.excluded_tokens, 1_203);
    }

    #[test]
    fn missing_data_is_not_free() {
        let mut e = Estimator::default();
        assert_eq!(e.clone().finish().subtotal.unwrap().nanos(), 0);
        e.observe(
            Some("gpt-5.5"),
            Usage {
                input: 272_001,
                ..Usage::ZERO
            },
            None,
        );
        e.observe(
            Some("gpt-5.5"),
            Usage {
                input: 20,
                ..Usage::ZERO
            },
            Some(false),
        );
        e.observe(
            Some("gpt-6-astra"),
            Usage {
                input: 100,
                ..Default::default()
            },
            Some(false),
        );
        let result = e.finish();
        assert_eq!(result.excluded_tokens, 272_121);
        assert!(result.subtotal.is_none());
    }
}
