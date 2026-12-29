//! Shared compatibility input, read directly from the Swift / .NET fixtures.
//! Keep the inventory independent of the parser under test. New cases should
//! be added at the source and reviewed against all three implementations.
#![forbid(unsafe_code)]

pub const NORMALIZATION: &str = include_str!("../../../Tests/Fixtures/usage-normalization-v1.json");
pub const CODEX: &str = include_str!("../../../Tests/Fixtures/codex-token-parser-v1.json");
pub const CLAUDE: &str = include_str!("../../../Tests/Fixtures/claude-usage-v1.json");
pub const PERIODS: &str = include_str!("../../../Tests/Fixtures/usage-periods-v1.json");
pub const REFRESH: &str = include_str!("../../../Tests/Fixtures/provider-refresh-v1.json");
pub const PAIRING: &str = include_str!("../../../Tests/Fixtures/mobile-pairing-v1.txt");

pub const INVENTORY: [(&str, &str, usize); 5] = [
    ("usage-normalization", NORMALIZATION, 13),
    ("codex-token-parser", CODEX, 20),
    ("claude-usage", CLAUDE, 10),
    ("usage-periods", PERIODS, 11),
    ("provider-refresh", REFRESH, 8),
];

/// Reference clock for cross-platform synthetic baselines. Existing fixtures
/// with explicit time zones and timestamps keep their own clocks.
pub const REFERENCE_TIME: &str = "2026-01-15T12:00:00Z";
