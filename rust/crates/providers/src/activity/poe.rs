//! Poe's point ledger uses a rolling 30-day window, a UTC calendar day,
//! and a maximum of five 100-entry pages. Never project an absent cost as zero.
use super::*;

struct Entry {
    at: Timestamp,
    points: f64,
    cost: Option<f64>,
    model: Option<String>,
    kind: Option<String>,
}

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let token = c.credential()?;
    let root = c
        .json(
            c.get("https://api.poe.com/usage/current_balance")
                .bearer_auth(token),
        )
        .await?;
    let mut rows = Rows::default();
    rows.amount(
        "points",
        "Current balance",
        decimal(&root["current_point_balance"]),
        "points",
    );
    let mut cursor: Option<String> = None;
    let mut seen_cursors = BTreeSet::new();
    let mut seen_ids = BTreeSet::new();
    let cutoff = c.now.as_second() - 30 * 86_400;
    let mut complete = false;
    let mut entries = Vec::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(4);
    for _ in 0..5 {
        let mut req = c
            .get("https://api.poe.com/usage/points_history?limit=100")
            .bearer_auth(token);
        if let Some(cursor) = &cursor {
            req = req.query(&[("starting_after", cursor)]);
        }
        let page = match tokio::time::timeout_at(deadline, c.json(req)).await {
            Ok(Ok(root)) => root,
            Ok(Err(Failure::Cancelled)) => return Err(Failure::Cancelled),
            _ if !rows.windows.is_empty() || !entries.is_empty() => break,
            Ok(Err(reason)) => return Err(reason),
            Err(_) => return Err(Failure::Unavailable),
        };
        let Some(items) = field(&page, &["data", "items", "results"]).as_array() else {
            break;
        };
        rows.partial |= items.len() > 100;
        let mut reached_cutoff = false;
        for item in items.iter().take(100) {
            let Some(at) = wire_date(field(item, &["creation_time", "timestamp", "created_at"]))
            else {
                rows.partial = true;
                continue;
            };
            if at.as_second() < cutoff {
                reached_cutoff = true;
                continue;
            }
            let Some(points) = positive(field(item, &["cost_points", "points", "point_cost"]))
                .filter(|_| at <= c.now)
            else {
                rows.partial = true;
                continue;
            };
            if let Some(id) = text(&item["query_id"])
                && !seen_ids.insert(id.to_owned())
            {
                continue;
            }
            entries.push(Entry {
                at,
                points,
                cost: positive(field(item, &["cost_usd", "usd"])),
                model: text(&item["bot_name"]).map(str::to_owned),
                kind: text(&item["usage_type"]).map(str::to_owned),
            });
        }
        cursor = text(&page["next_cursor"])
            .or_else(|| {
                if page["has_more"] == true {
                    text(&items.last()?["query_id"])
                } else {
                    None
                }
            })
            .map(str::to_owned);
        if reached_cutoff || cursor.is_none() && page["has_more"] != true {
            complete = true;
            break;
        }
        if items.is_empty() || cursor.is_none() || !seen_cursors.insert(cursor.clone()) {
            break;
        }
    }
    rows.partial |= !complete;
    if !entries.is_empty() {
        summarize(&mut rows, c.now, entries);
    }
    Ok(rows)
}

fn summarize(rows: &mut Rows, now: Timestamp, mut entries: Vec<Entry>) {
    entries.sort_by_key(|row| std::cmp::Reverse(row.at));
    let today = now.to_zoned(TimeZone::UTC).date();
    for (id, label, cutoff) in [
        (
            "today",
            "Today (UTC)",
            now.as_second().div_euclid(86400) * 86400,
        ),
        ("week", "Last 7 days", now.as_second() - 7 * 86400),
        ("history", "Last 30 days", now.as_second() - 30 * 86400),
    ] {
        let end = entries.partition_point(|entry| entry.at.as_second() >= cutoff);
        let slice = &entries[..end];
        let start = rows.windows.len();
        let mut costs = slice.iter().filter_map(|e| e.cost);
        if let Some(first) = costs.next() {
            let cost = first + costs.sum::<f64>();
            let name = if slice.iter().all(|entry| entry.cost.is_some()) {
                "Cost"
            } else {
                "Reported cost subtotal"
            };
            rows.amount(&format!("{id}-cost"), name, Some(cost), "USD");
        }
        rows.counter(
            &format!("{id}-requests"),
            "Requests",
            Some(end as i64),
            "requests",
        );
        rows.amount(
            id,
            "Points",
            Some(slice.iter().map(|entry| entry.points).sum()),
            "points",
        );
        rows.section(start, label);
    }
    let mut models: BTreeMap<&str, f64> = BTreeMap::new();
    let mut kinds: BTreeMap<&str, f64> = BTreeMap::new();
    for row in &entries {
        if let Some(model) = row.model.as_deref() {
            *models.entry(model).or_default() += row.points;
        }
        if let Some(kind) = row.kind.as_deref() {
            *kinds.entry(kind).or_default() += row.points;
        }
    }
    let start = rows.windows.len();
    for (values, name, id, num) in [
        (models, "Top model", "model", 1),
        (kinds, "Usage type", "kind", 2),
    ] {
        let mut ranked: Vec<_> = values.into_iter().collect();
        ranked.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(b.0)));
        for (i, (value, n)) in ranked.into_iter().take(num).enumerate() {
            rows.amount(
                &format!("{id}-{}", i + 1),
                &format!("{name} · {value}"),
                Some(n),
                "points",
            );
        }
    }
    rows.section(start, "Breakdown · 30 days");
    let start = rows.windows.len();
    for (i, entry) in entries.iter().take(3).enumerate() {
        let mut title = entry.at.strftime("%m-%d %H:%M UTC").to_string();
        for label in [entry.model.as_deref(), entry.kind.as_deref()]
            .into_iter()
            .flatten()
        {
            title.push_str(" · ");
            title.push_str(label);
        }
        rows.amount(
            &format!("recent-{}", i + 1),
            &title,
            Some(entry.points),
            "points",
        );
    }
    rows.section(start, "Recent activity");
    if entries.iter().any(|e| e.cost.is_some()) {
        rows.cost_usage = Some(ledger(
            today,
            30,
            entries
                .into_iter()
                .rev()
                .map(|e| CostEntry {
                    date: e.at.to_zoned(TimeZone::UTC).date(),
                    model: e.model,
                    requests: Some(1),
                    cost: e.cost,
                    ..Default::default()
                })
                .collect(),
        ));
    }
}
