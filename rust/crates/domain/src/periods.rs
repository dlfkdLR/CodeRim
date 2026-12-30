//! Calendar periods use the first valid instant of each *local* day. All
//! public ranges are inclusive to keep the exact measurement instant visible.
use crate::Usage;
use jiff::{Timestamp, ToSpan, Zoned, civil::Date, tz::TimeZone};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WeekStart {
    Sunday,
    #[default]
    Monday,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Period {
    #[default]
    Today,
    Week,
    Month,
    AllTime,
}
impl Period {
    pub const ALL: [Self; 4] = [Self::Today, Self::Week, Self::Month, Self::AllTime];
    pub fn key(self) -> &'static str {
        match self {
            Self::Today => "today",
            Self::Week => "week",
            Self::Month => "month",
            Self::AllTime => "all-time",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Bounds {
    pub now_ms: i64,
    pub today: i64,
    pub week: i64,
    pub month: i64,
}

fn midnight(day: Date, zone: &TimeZone) -> Result<i64, jiff::Error> {
    Ok(day.to_zoned(zone.clone())?.timestamp().as_millisecond())
}

impl Bounds {
    pub fn new(now: &Zoned, start: WeekStart) -> Result<Self, jiff::Error> {
        let day = now.date();
        let offset = match start {
            WeekStart::Sunday => day.weekday().to_sunday_zero_offset(),
            WeekStart::Monday => day.weekday().to_monday_zero_offset(),
        };
        let zone = now.time_zone();
        Ok(Self {
            now_ms: now.timestamp().as_millisecond(),
            today: midnight(day, zone)?,
            week: midnight(day.checked_sub(offset.days())?, zone)?,
            month: midnight(day.first_of_month(), zone)?,
        })
    }

    pub fn at(now_ms: i64, zone: TimeZone, start: WeekStart) -> Result<Self, jiff::Error> {
        Self::new(&Timestamp::from_millisecond(now_ms)?.to_zoned(zone), start)
    }

    pub fn start(self, period: Period) -> i64 {
        match period {
            Period::Today => self.today,
            Period::Week => self.week,
            Period::Month => self.month,
            Period::AllTime => i64::MIN,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Quality {
    #[default]
    Unavailable,
    Exact,
    Partial,
}

/// Independent of publication time. An older repair affects all-time
/// completeness, but not the quality of an unrelated current month/week.
#[derive(Debug, Clone, Eq, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub periods_as_of_ms: i64,
    pub updated_ms: Option<i64>,
    pub totals: [Usage; 4],
    /// Saturation is specific to the affected aggregate, so an older
    /// all-time overflow must not label today's exact count as partial.
    #[serde(skip)]
    pub overflowed: [bool; 4],
    pub has_evidence: bool,
    pub quality: Quality,
}

impl Summary {
    pub fn empty(bounds: Bounds) -> Self {
        Self {
            periods_as_of_ms: bounds.now_ms,
            updated_ms: None,
            totals: [Usage::ZERO; 4],
            overflowed: [false; 4],
            has_evidence: false,
            quality: Quality::Unavailable,
        }
    }
    pub fn usage(&self, period: Period) -> Usage {
        self.totals[period as usize]
    }
    pub fn observe(&mut self, bounds: Bounds, at: i64, usage: Usage) {
        if at > bounds.now_ms {
            return;
        }
        if !usage.is_valid() {
            self.repair(bounds, at);
            return;
        }
        self.updated_ms = Some(self.updated_ms.map_or(at, |last| at.max(last)));
        if self.quality == Quality::Unavailable {
            self.quality = Quality::Exact;
        }
        for period in Period::ALL {
            if at >= bounds.start(period) {
                let row = &mut self.totals[period as usize];
                let (sum, overflow) = row.sum_with_overflow(usage);
                *row = sum;
                if overflow {
                    self.overflowed[period as usize] = true;
                    self.has_evidence = true;
                    if period != Period::AllTime {
                        self.quality = Quality::Partial;
                    }
                }
            }
        }
    }
    pub fn repair(&mut self, bounds: Bounds, at: i64) {
        if at <= bounds.now_ms {
            self.has_evidence = true;
            if at >= bounds.week.min(bounds.month) {
                self.quality = Quality::Partial;
            }
        }
    }

    /// Swift v18 distinguished an incomplete current period from older or
    /// pending analytics. A source of unknown date affects every period.
    pub fn legacy_quality(
        &mut self,
        bounds: Bounds,
        undated: bool,
        through: Option<i64>,
        backfill: bool,
    ) {
        if self.updated_ms.is_none() {
            return;
        }
        self.has_evidence |= undated || through.is_some() || backfill;
        if undated || through.is_some_and(|ms| ms >= bounds.week.min(bounds.month)) {
            self.quality = Quality::Partial;
        }
    }
}

/// Compare through the same local time rather than subtracting multiples
/// of 86,400 seconds. There is no previous all-time interval.
pub fn previous(
    now: &Zoned,
    week_start: WeekStart,
    period: Period,
) -> Result<Option<(i64, i64)>, jiff::Error> {
    let shift = match period {
        Period::Today => 1.day(),
        Period::Week => 7.days(),
        Period::Month => 1.month(),
        Period::AllTime => return Ok(None),
    };
    let prior = now
        .datetime()
        .checked_sub(shift)?
        .to_zoned(now.time_zone().clone())?;
    let end = prior
        .timestamp()
        .as_millisecond()
        .min(Bounds::new(now, week_start)?.start(period) - 1);
    let bounds = Bounds::at(end, now.time_zone().clone(), week_start)?;
    Ok(Some((bounds.start(period), end)))
}
