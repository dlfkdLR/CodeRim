use super::*;
use std::collections::BTreeSet;

pub(super) async fn read(c: &Client<'_>, auth: &str) -> Result<Rows, Failure> {
    let request = c
        .get("https://ai.zoom.us/ai-computer/api/v1/credits/status")
        .bearer_auth(auth)
        .header("Origin", "https://zoommate.zoom.us")
        .header("Referer", "https://zoommate.zoom.us/");
    let root = c.json(request).await?;
    let info = &root["data"]["credit_status"];
    let mut rows = Rows::default();
    let used = positive(&info["used_credit"]);
    let left = positive(&info["remaining_credit"]);
    let cap = positive(&info["budget_cap"]).filter(|x| *x > 0.);
    let unlimited = info["is_unlimited"] == true;
    let end = wire_date(&info["cycle_end_date"]);
    let display = match (unlimited, used, cap, left) {
        (true, ..) => Some("Unlimited".into()),
        (_, Some(n), Some(t), _) => Some(format!("{n:.2} / {t:.2} credits")),
        (_, _, _, Some(l)) => Some(format!("{l:.2} credits remaining")),
        (_, Some(n), _, _) => Some(format!("{n:.2} credits used")),
        _ => None,
    };
    rows.add(Window {
        id: "credits".into(),
        name: "Credits".into(),
        used_percent: if unlimited {
            None
        } else {
            ratio(used, cap).map(|n| n.min(100.))
        },
        resets_at: if unlimited || cap.is_none() {
            None
        } else {
            end
        },
        duration_minutes: duration(wire_date(&info["cycle_start_date"]), end),
        unit: Some("credits".into()),
        display_value: display,
        ..Default::default()
    });
    rows.amount(
        "overage",
        "Overage",
        positive(&info["overage_credit"]).filter(|n| *n > 0.),
        "credits",
    );
    if rows.windows.is_empty() && info.is_object() && info.get("is_unlimited").is_some() {
        rows.description("credit-status", "Credits", "Quota not reported");
    }
    if !rows.windows.is_empty() {
        // The primary account response remains usable on a slow or
        // unavailable history endpoint. A cancellation still propagates.
        let run = history(c, auth, &mut rows);
        match tokio::time::timeout(std::time::Duration::from_secs(4), run).await {
            Ok(Ok(())) => {}
            Ok(Err(Failure::Cancelled)) => return Err(Failure::Cancelled),
            _ => rows.partial = true,
        }
    }
    Ok(rows)
}

async fn history(c: &Client<'_>, auth: &str, rows: &mut Rows) -> Result<(), Failure> {
    let zone = TimeZone::system();
    let today = c.now.to_zoned(zone.clone()).date();
    let from = today
        .checked_sub(jiff::Span::new().days(29))
        .and_then(|day| day.to_zoned(zone.clone()))
        .map_err(|_| Failure::Invalid)?
        .timestamp();
    let mut seen = BTreeSet::new();
    let (mut day_total, mut month) = (0., 0.);
    let mut complete = false;
    let mut processed = 0;
    let mut valid = false;
    for page in 0..20 {
        let request = c
            .get("https://ai.zoom.us/ai-computer/api/v1/credits/history")
            .bearer_auth(auth)
            .header("Origin", "https://zoommate.zoom.us")
            .header("Referer", "https://zoommate.zoom.us/")
            .query(&[
                ("app_id", "demo_app"),
                ("limit", "50"),
                ("page", &page.to_string()),
                ("sort_by", "time"),
                ("sort_order", "desc"),
                ("start_time", &from.to_string()),
                ("end_time", &c.now.to_string()),
            ]);
        let envelope = c.json(request).await?;
        let data = &envelope["data"];
        let records = data["records"]
            .as_array()
            .filter(|list| list.len() <= 50)
            .ok_or(Failure::Invalid)?;
        let total = count(&data["total"]);
        let mut stale = !records.is_empty();
        let mut duplicates = 0;
        for record in records {
            let Some(at) = wire_date(&record["time"]) else {
                rows.partial = true;
                continue;
            };
            if at < from {
                continue;
            }
            stale = false;
            if record["is_deleted"] == true {
                continue;
            }
            let Some(cost) = positive(&record["cost"]).filter(|_| at <= c.now) else {
                rows.partial = true;
                continue;
            };
            if let Some(id) = text(&record["session_id"])
                && !seen.insert((id.to_owned(), at))
            {
                duplicates += 1;
                continue;
            }
            valid = true;
            month += cost;
            if at.to_zoned(zone.clone()).date() == today {
                day_total += cost;
            }
        }
        processed += records.len() as i64;
        if stale || total.is_some_and(|n| n <= processed) || total.is_none() && records.len() < 50 {
            complete = true;
            valid |= total == Some(0);
            break;
        }
        if records.is_empty() || records.len() == duplicates {
            break;
        }
    }
    rows.partial |= !complete;
    if valid {
        rows.amount("today", "Today", Some(day_total), "credits");
        rows.amount("history", "Last 30 days", Some(month), "credits");
    }
    Ok(())
}
