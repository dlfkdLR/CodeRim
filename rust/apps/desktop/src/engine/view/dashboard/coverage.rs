//! One notice for the chart and its drill-down. Show a date only when
//! the store can attribute the gap to an interval on the chart.
use super::*;
use coderim_storage::PartialCause;

impl App {
    fn gap_label(&self, report: &Report, bucket: &analytics::Bucket) -> String {
        // Keep the offset on repeated hours. For a multi-year series, keep
        // the year even though it is left off the short axis labels.
        match bucket.grain {
            Grain::Hour => bucket
                .label
                .split_once(' ')
                .map_or_else(|| bucket.label.clone(), |(_, time)| time.to_owned()),
            Grain::Day if report.selection.range == Range::All => bucket.label.clone(),
            _ => self.axis_label(bucket),
        }
    }

    fn affected_intervals(&self, report: &Report) -> Option<String> {
        if let Some(key) = report
            .selection
            .bucket
            .as_deref()
            .filter(|_| report.data.partial)
        {
            let selected = report
                .buckets
                .iter()
                .find(|point| point.label == key)
                .map(|point| self.gap_label(report, point))
                .unwrap_or_else(|| key.to_owned());
            return Some(format!("{} {selected}", self.text("선택 구간", "Selected")));
        }
        // The store classifies the latest observation in the visible range.
        let mut partial = report.buckets.iter().rev().filter(|b| b.partial);
        let label = self.gap_label(report, partial.next()?);
        Some(match partial.count() {
            0 => label,
            rest if self.prefs.ko => format!("{label} 외 {rest}개 구간"),
            1 => format!("{label} and 1 other interval"),
            rest => format!("{label} and {rest} other intervals"),
        })
    }

    pub(super) fn chart_notice(&self, report: &Report) -> Option<Item> {
        let selected = report.selection.bucket.is_some() && report.data.partial;
        let (cause, tokens) = if selected {
            (report.data.partial_cause?, report.data.usage.total())
        } else {
            (report.chart_partial_cause?, report.chart_tokens)
        };
        let mut scope = selected.then(|| self.text("선택 구간", "Selected interval").to_owned());
        let message = match cause {
            // The source warning already explains how to restore access.
            // Its scope is unknown, so don't flag a specific day here.
            PartialCause::Unreadable => return None,
            PartialCause::Overflow => self.text(
                "토큰 합계가 표시 범위를 넘었습니다. 기간을 줄여 확인하세요.",
                "The token total exceeds the display limit. Try a shorter date range.",
            ),
            PartialCause::HistoryCleared => self.text(
                "기록을 지운 시점 이후의 사용량만 표시합니다.",
                "Only usage recorded after history was cleared is shown.",
            ),
            PartialCause::Legacy => self.text(
                "이전 기록 일부를 읽지 못해 확인된 사용량만 표시합니다.",
                "Some older records are incomplete. Only verified usage is shown.",
            ),
            PartialCause::OversizedRecord => {
                // Oversized lines have no decoded timestamp. Their marker
                // is dated at discovery, not necessarily when usage occurred.
                scope = self.affected_intervals(report).map(|time| {
                    if selected {
                        time
                    } else if self.prefs.ko {
                        format!("감지 시점 {time}")
                    } else {
                        format!("Detected {time}")
                    }
                });
                if tokens == 0 {
                    self.text(
                        "한 줄이 1 MiB를 넘는 기록이 있어 토큰 수를 확인할 수 없습니다.",
                        "A log line exceeded 1 MiB. No token count could be verified.",
                    )
                } else {
                    self.text(
                        "1 MiB를 넘는 줄은 합계에서 제외했습니다.",
                        "The total excludes log lines larger than 1 MiB.",
                    )
                }
            }
            PartialCause::UnresolvedBaseline => {
                scope = self.affected_intervals(report);
                if tokens == 0 {
                    self.text(
                        "이전 누적값이 없어 사용량을 계산할 수 없습니다.",
                        "An earlier token count is missing, so usage could not be calculated.",
                    )
                } else {
                    self.text(
                        "이전 누적값이 없는 기록은 빼고 확인된 토큰만 합산했습니다.",
                        "Some starting counts are missing. Totals include verified tokens only.",
                    )
                }
            }
            PartialCause::IncompleteRecords => {
                scope = self.affected_intervals(report);
                if tokens == 0 {
                    self.text(
                        "기록이 불완전해 토큰 수를 확인할 수 없습니다.",
                        "Incomplete records prevent a reliable token count.",
                    )
                } else {
                    self.text(
                        "기록이 불완전해 확인된 토큰만 합산했습니다.",
                        "Some records are incomplete. Totals include verified tokens only.",
                    )
                }
            }
        };
        Some(Item::Warning(match scope {
            Some(place) => format!("{place} · {message}"),
            None => message.into(),
        }))
    }
}
