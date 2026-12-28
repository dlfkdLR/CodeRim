//! Account usage endpoints. The platform supplies a service-specific,
//! authorized credential for these fixed origins. There is no browser,
//! login database, account discovery or cross-region retry here.
use crate::{Failure, http::Client, value::*};
use coderim_contracts::Window;
use serde_json::{Value, json};

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let auth = c.credential()?;
    match c.id() {
        "t3chat" => {
            let input = json!({"0":{"json":{"sessionId":null},"meta":{"values":{"sessionId":["undefined"]}}}});
            let request = c
                .get("https://t3.chat/api/trpc/getCustomerData?batch=1")
                .query(&[("input", input.to_string())])
                .header("Cookie", auth)
                .header("Origin", "https://t3.chat")
                .header("Referer", "https://t3.chat/settings/customization");
            let reply = c.send(request).await?.checked()?;
            for line in reply.bytes.split(|b| *b == b'\n') {
                let Ok(root) = crate::wire::parse(line) else {
                    continue;
                };
                let Some(data) = objects(&root).into_iter().find(|v| {
                    v.get("usageFourHourPercentage").is_some()
                        || v.get("usageMonthPercentage").is_some()
                        || v.get("usagePeriodPercentage").is_some()
                }) else {
                    continue;
                };
                let mut rows = Rows {
                    plan: text(&data["subscription"]["productName"])
                        .or_else(|| text(&data["subTier"]))
                        .map(str::to_owned),
                    ..Default::default()
                };
                rows.percent(
                    "base",
                    "Base",
                    positive(&data["usageFourHourPercentage"]).map(|n| n.min(100.)),
                    date(field(
                        data,
                        &["usageFourHourNextResetAt", "usageWindowNextResetAt"],
                    )),
                    240,
                );
                rows.percent(
                    "overage",
                    "Overage",
                    positive(field(
                        data,
                        &["usageMonthPercentage", "usagePeriodPercentage"],
                    ))
                    .map(|n| n.min(100.)),
                    date(&data["subscription"]["currentPeriodEnd"]),
                    0,
                );
                return Ok(rows);
            }
            Err(Failure::Invalid)
        }
        "manus" => {
            let request = c
                .post("https://api.manus.im/user.v1.UserService/GetAvailableCredits")
                .bearer_auth(auth)
                .header("Origin", "https://manus.im")
                .header("Referer", "https://manus.im/")
                .header("Connect-Protocol-Version", "1")
                .json(&json!({}));
            let root = c.json(request).await?;
            let data = ["data", "result", "response", "availableCredits"]
                .iter()
                .find_map(|k| root.get(*k).filter(|v| v.is_object()))
                .unwrap_or(&root);
            let mut rows = Rows::default();
            for (id, label, key, maximum, reset) in [
                (
                    "monthly",
                    "Monthly credits",
                    "periodicCredits",
                    "proMonthlyCredits",
                    None,
                ),
                (
                    "refresh",
                    "Refresh credits",
                    "refreshCredits",
                    "maxRefreshCredits",
                    date(&data["nextRefreshTime"]),
                ),
            ] {
                if let Some((left, total)) = positive(&data[key])
                    .zip(positive(&data[maximum]))
                    .filter(|(_, t)| *t > 0.)
                {
                    rows.add(Window {
                        id: id.into(),
                        name: label.into(),
                        used_percent: ratio(Some((total - left).max(0.)), Some(total)),
                        remaining_count: count(&data[key]),
                        unit: Some("credits".into()),
                        display_value: Some(format!("{left} / {total} credits remaining")),
                        resets_at: reset,
                        ..Default::default()
                    });
                }
            }
            rows.amount(
                "balance",
                "Credit balance",
                positive(&data["totalCredits"]),
                "credits",
            );
            rows.amount(
                "free",
                "Free credits",
                positive(&data["freeCredits"]),
                "credits",
            );
            Ok(rows)
        }
        "qoder" => {
            let origin = match c.setting("region").unwrap_or("international") {
                "international" | "intl" => "https://qoder.com",
                "china" | "cn" => "https://qoder.com.cn",
                _ => return Err(Failure::Invalid),
            };
            let request = c
                .get(format!("{origin}/api/v2/me/usages/big_model_credits"))
                .header("Cookie", auth)
                .header("Origin", origin)
                .header("Referer", format!("{origin}/account/usage"))
                .header("X-Requested-With", "XMLHttpRequest")
                .header("Bx-V", "2.5.35");
            let root = c.json(request).await?;
            let quota = field(
                field(&root, &["totalQuota", "total_quota"]),
                &["quotaSummary", "quota_summary"],
            );
            let shared = field(
                field(&root, &["sharedQuota", "shared_quota"]),
                &["quotaSummary", "quota_summary"],
            );
            let read = |v: &Value, keys: &[&str]| positive(field(v, keys)).ok_or(Failure::Invalid);
            let used = read(quota, &["usedValue", "used_value"])?;
            let total = read(quota, &["limitValue", "limit_value"])?;
            let (used, total, percent) = if shared.is_object() {
                (
                    used + read(shared, &["usedValue", "used_value"])?,
                    total + read(shared, &["limitValue", "limit_value"])?,
                    None,
                )
            } else {
                (
                    used,
                    total,
                    positive(field(quota, &["usagePercentage", "usage_percentage"])),
                )
            };
            let mut rows = Rows::default();
            rows.add(Window {
                id: "credits".into(),
                name: "Model credits".into(),
                unit: Some("credits".into()),
                display_value: Some(format!("{used} / {total} credits")),
                used_percent: percent
                    .or_else(|| ratio(Some(used), Some(total)))
                    .map(|n| n.min(100.)),
                resets_at: date(field(&root, &["nextResetAt", "next_reset_at"])),
                ..Default::default()
            });
            Ok(rows)
        }
        "perplexity" => {
            let request = c
                .get("https://www.perplexity.ai/rest/billing/credits?version=2.18&source=default")
                .header("Cookie", auth)
                .header("Origin", "https://www.perplexity.ai")
                .header("Referer", "https://www.perplexity.ai/account/usage");
            let data = c.json(request).await?;
            let mut used = positive(field(&data, &["total_usage_cents", "totalUsageCents"]))
                .ok_or(Failure::Invalid)?;
            let mut totals = [0.; 3];
            let mut promo_expiry = None;
            for grant in list(field(&data, &["credit_grants", "creditGrants"])) {
                let Some(n) = positive(field(grant, &["amount_cents", "amountCents"])) else {
                    continue;
                };
                match text(&grant["type"]) {
                    Some("recurring") => totals[0] += n,
                    Some("purchased") => totals[1] += n,
                    Some("promotional") => {
                        let expiry = date(field(grant, &["expires_at_ts", "expiresAtTs"]));
                        if expiry.is_some_and(|t| t <= c.now) {
                            continue;
                        }
                        promo_expiry = promo_expiry.into_iter().chain(expiry).min();
                        totals[2] += n;
                    }
                    _ => (),
                }
            }
            totals[1] = totals[1].max(
                positive(field(
                    &data,
                    &[
                        "current_period_purchased_cents",
                        "currentPeriodPurchasedCents",
                    ],
                ))
                .unwrap_or_default(),
            );
            let mut rows = Rows::default();
            let renewal = date(field(&data, &["renewal_date_ts", "renewalDateTs"]));
            for ((id, label, reset), limit) in [
                ("recurring", "Recurring credits", renewal),
                ("purchased", "Purchased credits", None),
                ("bonus", "Promotional credits", promo_expiry),
            ]
            .into_iter()
            .zip(totals)
            {
                if limit <= 0. {
                    continue;
                }
                let taken = used.min(limit);
                used -= taken;
                rows.add(Window {
                    id: id.into(),
                    name: label.into(),
                    used_percent: ratio(Some(taken), Some(limit)),
                    unit: Some("credits".into()),
                    display_value: Some(format!("{taken} / {limit} credits")),
                    resets_at: reset,
                    ..Default::default()
                });
            }
            Ok(rows)
        }
        _ => Err(Failure::Unsupported),
    }
}
