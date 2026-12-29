//! Coding Plan and Token Plan use different wire formats. In both cases the
//! selected region determines the only host that can receive authorization.
use crate::{
    Failure,
    http::{Client, key},
    value::*,
    wire,
};
use coderim_contracts::Window;
use jiff::Timestamp;
use serde_json::{Value, json};

const CN: &str = "https://bailian.console.aliyun.com";
const INTL: &str = "https://modelstudio.console.alibabacloud.com";

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let auth = c.credential()?;
    if c.id() == "alibaba" {
        let (host, region, product) = match c.setting("region").unwrap_or("intl") {
            "cn" => (CN, "cn-beijing", "sfm_codingplan_public_cn"),
            "intl" => (INTL, "ap-southeast-1", "sfm_codingplan_public_intl"),
            _ => return Err(Failure::Invalid),
        };
        let request = c
            .post(format!("{host}/data/api.json"))
            .query(&[
                (
                    "action",
                    "zeldaEasy.broadscope-bailian.codingPlan.queryCodingPlanInstanceInfoV2",
                ),
                ("product", "broadscope-bailian"),
                ("api", "queryCodingPlanInstanceInfoV2"),
                ("currentRegionId", region),
            ])
            .header("x-api-key", auth)
            .header("x-dashscope-api-key", auth)
            .header("Origin", host)
            .header("Referer", format!("{host}/{region}/"))
            .json(&json!({"queryCodingPlanInstanceInfoRequest":{"commodityCode":product}}));
        let mut root = c.json(request).await?;
        expand(&mut root, 0, &mut 32768)?;
        validate(&root, true)?;
        return coding(&root, c.now);
    }
    let plan = Plan::new(c)?;
    let main = plan.fetch(c, auth, "usage").await?;
    let mut missing = false;
    let mut details = [Value::Null, Value::Null];
    if plan.personal
        && objects(&main)
            .iter()
            .any(|v| v.get("per5HourPercentage").is_some() || v.get("per1WeekPercentage").is_some())
    {
        for (slot, kind) in details.iter_mut().zip(["subscription", "quota-config"]) {
            match plan.fetch(c, auth, kind).await {
                Ok(v) => *slot = v,
                Err(Failure::Invalid | Failure::Unavailable) => missing = true,
                Err(other) => return Err(other),
            }
        }
    }
    let mut rows = token(&main, &details[0], &details[1])?;
    rows.partial |= missing;
    Ok(rows)
}

// Some responses wrap JSON as strings inside several nested result envelopes.
fn expand(v: &mut Value, depth: usize, remaining: &mut usize) -> Result<(), Failure> {
    if depth > 12 || *remaining == 0 {
        return Err(Failure::Invalid);
    }
    *remaining -= 1;
    if let Some(s) = v
        .as_str()
        .map(str::trim)
        .filter(|s| s.starts_with(['{', '[']))
    {
        *v = wire::parse(s.as_bytes())?;
    }
    match v {
        Value::Array(array) => {
            for nested in array {
                expand(nested, depth + 1, remaining)?;
            }
        }
        Value::Object(map) => {
            for nested in map.values_mut() {
                expand(nested, depth + 1, remaining)?;
            }
        }
        _ => (),
    }
    Ok(())
}

fn validate(root: &Value, coding: bool) -> Result<(), Failure> {
    let frames = objects(root);
    if frames.len() >= 2048 {
        return Err(Failure::Invalid);
    }
    for v in frames {
        for name in [
            "code",
            "statusCode",
            "status_code",
            "errorCode",
            "Code",
            "message",
            "statusMessage",
            "status_msg",
            "errorMsg",
            "Message",
            "msg",
            "status",
        ] {
            let s = text(&v[name]).unwrap_or_default().to_ascii_lowercase();
            if s.contains("workspace.notauthor") {
                return Err(Failure::AccessDenied);
            }
            if s.contains("login") || s.contains("log in") || s.contains("console session") {
                return Err(if coding {
                    Failure::Unsupported
                } else {
                    Failure::NeedsAuth
                });
            }
            if [
                "unauthor",
                "forbidden",
                "tokenerror",
                "request has expired",
                "invalidapikey",
            ]
            .iter()
            .any(|m| s.contains(m))
            {
                return Err(Failure::NeedsAuth);
            }
        }
        for name in ["code", "statusCode", "status_code"] {
            if v[name].is_null() {
                continue;
            }
            match count(&v[name]) {
                Some(0 | 200) => (),
                Some(401 | 403) => return Err(Failure::NeedsAuth),
                Some(429) => return Err(Failure::RateLimited),
                None if !coding && v[name].is_string() => (),
                _ => return Err(Failure::Invalid),
            }
        }
        for name in ["success", "Success", "successResponse"] {
            if !v[name].is_null() && v[name] != true && v[name] != "true" {
                return Err(Failure::Invalid);
            }
        }
    }
    Ok(())
}

fn active(v: &Value, now: Timestamp) -> Result<i8, Failure> {
    if let Some(s) = text(field(v, &["status", "instanceStatus"])) {
        match s.to_ascii_uppercase().as_str() {
            "ACTIVE" | "VALID" => return Ok(3),
            "EXPIRED" | "INACTIVE" | "INVALID" | "DISABLED" | "TERMINATED" | "STOPPED" => {
                return Ok(-1);
            }
            _ => (),
        }
    }
    let flag = field(v, &["isActive", "active"]);
    if !flag.is_null() {
        if let Some(b) = flag.as_bool() {
            return Ok(if b { 3 } else { -1 });
        }
        return match text(flag).map(str::to_ascii_lowercase).as_deref() {
            Some("true" | "1" | "yes" | "active" | "valid") => Ok(3),
            Some("false" | "0" | "no" | "inactive" | "invalid" | "expired") => Ok(-1),
            _ if flag == 1 => Ok(3),
            _ if flag == 0 => Ok(-1),
            _ => Err(Failure::Invalid),
        };
    }
    Ok(i8::from(
        ["endTime", "periodEndTime", "expireTime", "expirationTime"]
            .iter()
            .any(|k| wire_date(&v[*k]).is_some_and(|t| t > now)),
    ))
}

fn alias<T: Eq>(
    v: &Value,
    prefix: &str,
    other: &str,
    field: &str,
    extract: fn(&Value) -> Option<T>,
) -> Result<Option<T>, Failure> {
    let mut result = None;
    for pre in [prefix, other] {
        if pre.is_empty() {
            continue;
        }
        let val = &v[format!("{pre}{field}")];
        if val.is_null() {
            continue;
        }
        let parsed = extract(val).ok_or(Failure::Invalid)?;
        if result.as_ref().is_some_and(|x| *x != parsed) {
            return Err(Failure::Invalid);
        }
        result = Some(parsed);
    }
    Ok(result)
}

fn coding(root: &Value, now: Timestamp) -> Result<Rows, Failure> {
    let frames = objects(root);
    let mut instances = None;
    let periods = [
        ("five-hour", "5-hour limit", 300, "per5Hour", "perFiveHour"),
        ("weekly", "Weekly limit", 10080, "perWeek", ""),
        (
            "monthly",
            "Monthly limit",
            43200,
            "perBillMonth",
            "perMonth",
        ),
    ];
    for v in &frames {
        for key in ["codingPlanInstanceInfos", "coding_plan_instance_infos"] {
            if v[key].is_null() {
                continue;
            }
            let array = v[key].as_array().ok_or(Failure::Invalid)?;
            if instances.is_some_and(|old| old != array) {
                return Err(Failure::Invalid);
            }
            instances = Some(array);
        }
        for (_, _, _, prefix, other) in periods {
            alias(v, prefix, other, "UsedQuota", count)?;
            alias(v, prefix, other, "TotalQuota", count)?;
            alias(v, prefix, other, "QuotaNextRefreshTime", wire_date)?;
        }
    }
    let mut selected = None;
    let mut best = 0;
    for item in instances.into_iter().flatten() {
        if !item.is_object() {
            return Err(Failure::Invalid);
        }
        let score = active(item, now)?;
        if selected.is_none() || score > best {
            selected = Some(item);
        }
        best = best.max(score);
    }
    let mut inspect = selected.map(objects).unwrap_or_default();
    if instances.is_none_or(|l| l.len() <= 1) {
        inspect.extend(frames);
    }
    let plan = inspect.iter().find_map(|v| {
        text(field(
            v,
            &[
                "planName",
                "plan_name",
                "packageName",
                "package_name",
                "instanceName",
                "instance_name",
            ],
        ))
    });
    let mut rows = Rows {
        plan: plan.map(str::to_owned),
        ..Default::default()
    };
    let mut reported = false;
    for info in &inspect {
        for (id, label, minutes, prefix, other) in periods {
            let used = alias(info, prefix, other, "UsedQuota", count)?;
            let total = alias(info, prefix, other, "TotalQuota", count)?;
            reported |= total.is_some();
            let (Some(used), Some(total)) = (used, total.filter(|n| *n > 0)) else {
                continue;
            };
            let mut reset = alias(info, prefix, other, "QuotaNextRefreshTime", wire_date)?;
            if minutes == 300
                && let Some(t) = reset.filter(|t| t.as_second() < now.as_second() + 60)
            {
                let next = t.as_second() + 18000;
                reset = epoch(if next >= now.as_second() + 60 {
                    next
                } else {
                    now.as_second() + 18000
                } as f64);
            }
            rows.add(Window {
                id: id.into(),
                name: label.into(),
                used_percent: ratio(Some(used.min(total) as f64), Some(total as f64)),
                duration_minutes: minutes,
                resets_at: reset,
                used_count: Some(used),
                remaining_count: Some((total - used).max(0)),
                unit: Some("requests".into()),
                display_value: Some(format!("{used} / {total} requests")),
                ..Default::default()
            });
        }
        if !rows.windows.is_empty() {
            break;
        }
    }
    if rows.windows.is_empty()
        && (reported
            || plan.is_some()
                && (best > 0 || inspect.iter().any(|v| active(v, now).is_ok_and(|n| n > 0))))
    {
        rows.partial = true;
        status(&mut rows, "Coding Plan", "Counters unavailable");
    }
    Ok(rows)
}

fn status(rows: &mut Rows, name: &str, display: &str) {
    rows.add(Window {
        id: "subscription".into(),
        name: name.into(),
        unit: Some("status".into()),
        display_value: Some(display.into()),
        ..Default::default()
    });
}

struct Plan {
    origin: &'static str,
    gateway: &'static str,
    region: &'static str,
    site: &'static str,
    product: String,
    personal: bool,
    dashboard: String,
    action: &'static str,
}

impl Plan {
    fn new(c: &Client<'_>) -> Result<Self, Failure> {
        if c.id() == "qwencloud" {
            c.required("sec_token")?;
            return Ok(Self {
                origin: "https://home.qwencloud.com",
                gateway: "https://cs-data.qwencloud.com",
                region: "ap-southeast-1",
                site: "QWENCLOUD",
                product: "sfm_tokenplansolo_public_intl".into(),
                personal: true,
                dashboard: "https://home.qwencloud.com/billing/subscription/token-plan-individual"
                    .into(),
                action: "IntlBroadScopeAspnGateway",
            });
        }
        let (cn, personal) = match c.setting("region").unwrap_or("intl") {
            "cn" => (true, false),
            "cn-personal" => (true, true),
            "intl" => (false, false),
            "intl-personal" => (false, true),
            _ => return Err(Failure::Invalid),
        };
        let (origin, gateway, region, site, action) = if cn {
            (
                CN,
                "https://bailian-cs.console.aliyun.com",
                "cn-beijing",
                "BAILIAN_ALIYUN",
                "BroadScopeAspnGateway",
            )
        } else {
            (
                INTL,
                "https://bailian-singapore-cs.alibabacloud.com",
                "ap-southeast-1",
                "MODELSTUDIO_ALBABACLOUD",
                "IntlBroadScopeAspnGateway",
            )
        };
        let product = format!(
            "sfm_tokenplan{}_{}",
            if personal { "solo_public" } else { "teams_dp" },
            if cn { "cn" } else { "intl" }
        );
        let dashboard = format!(
            "{origin}/{region}/?tab=plan#/efm/subscription/token-plan{}",
            if personal { "/personal" } else { "" }
        );
        Ok(Self {
            origin,
            gateway: if personal { gateway } else { origin },
            region,
            site,
            action,
            product,
            dashboard,
            personal,
        })
    }

    async fn fetch(&self, c: &Client<'_>, auth: &str, kind: &str) -> Result<Value, Failure> {
        let mut req = c
            .post(format!("{}/data/api.json", self.gateway))
            .header("Cookie", auth)
            .header("Origin", self.origin)
            .header("Referer", &self.dashboard)
            .header("X-Requested-With", "XMLHttpRequest");
        let mut form = vec![("region", self.region.to_owned())];
        if let Some(sec) = c.setting("sec_token") {
            form.push(("sec_token", key(sec)?.into()));
        }
        if let Some(csrf) = c.setting("csrf") {
            req = req
                .header("x-csrf-token", key(csrf)?)
                .header("x-xsrf-token", csrf);
        }
        if self.personal {
            let api = format!("zeldaHttp.apikeyMgr./tokenplan/personal/api/v2/{kind}");
            req = req.query(&[
                ("action", self.action),
                ("product", "sfm_bailian"),
                ("api", api.as_str()),
                ("_v", "undefined"),
            ]);
            let mut params = json!({"feTraceId":uuid::Uuid::new_v4().to_string(),"feURL":self.dashboard,
                "protocol":"V2","console":"ONE_CONSOLE","productCode":"p_efm","domain":self.origin.trim_start_matches("https://"),
                "consoleSite":self.site,"userNickName":"","userPrincipalName":"","xsp_lang":"en-US"});
            if c.id() != "qwencloud" {
                params["switchUserType"] = json!(3);
            }
            let mut data = json!({"cornerstoneParam":params});
            if kind == "subscription" {
                data["commodityCode"] = json!(self.product);
            }
            form.extend([
                ("product", "sfm_bailian".into()),
                ("action", self.action.into()),
                ("language", "en-US".into()),
                (
                    "params",
                    json!({"Api":api,"V":"1.0","Data":data}).to_string(),
                ),
            ]);
        } else {
            req = req.query(&[
                ("action", "GetSubscriptionSummary"),
                ("product", "BssOpenAPI-V3"),
                ("_tag", ""),
            ]);
            form.extend([
                ("product", "BssOpenAPI-V3".into()),
                ("action", "GetSubscriptionSummary".into()),
                ("params", json!({"ProductCode":self.product}).to_string()),
            ]);
        }
        let mut result = c.json(req.form(&form)).await?;
        expand(&mut result, 0, &mut 32768)?;
        validate(&result, false)?;
        Ok(result)
    }
}

pub(super) fn exported(data: &Value) -> Result<Rows, Failure> {
    let mut body = data.clone();
    expand(&mut body, 0, &mut 32768)?;
    validate(&body, false)?;
    let main = body.get("usage").filter(|v| v.is_object()).unwrap_or(&body);
    token(main, &body["subscription"], &body["quotaConfig"])
}

fn token(main: &Value, subscription: &Value, config: &Value) -> Result<Rows, Failure> {
    let frames = objects(main);
    let plan = objects(subscription)
        .into_iter()
        .chain(frames.iter().copied())
        .find_map(|v| {
            text(field(
                v,
                &[
                    "specCode",
                    "spec_code",
                    "planName",
                    "plan_name",
                    "packageName",
                    "commodityName",
                    "SpecType",
                    "ProductName",
                    "productName",
                ],
            ))
        });
    let mut rows = Rows {
        plan: plan.map(str::to_owned),
        ..Default::default()
    };
    if let Some(info) = frames.iter().find(|v| {
        positive(&v["per5HourPercentage"]).is_some() || positive(&v["per1WeekPercentage"]).is_some()
    }) {
        let quota = plan
            .map(str::to_lowercase)
            .and_then(|name| objects(config).into_iter().find_map(|v| v.get(&name)))
            .unwrap_or(&Value::Null);
        for (id, label, minutes, prefix, maximum) in [
            (
                "five-hour",
                "5-hour limit",
                300,
                "per5Hour",
                field(quota, &["five_hour", "fiveHour"]),
            ),
            (
                "weekly",
                "Weekly limit",
                10080,
                "per1Week",
                &quota["weekly"],
            ),
        ] {
            let Some(percent) =
                positive(&info[format!("{prefix}Percentage")]).map(|n| (n * 100.).min(100.))
            else {
                continue;
            };
            rows.add(Window {
                id: id.into(),
                name: label.into(),
                used_percent: Some(percent),
                resets_at: wire_date(&info[format!("{prefix}ResetTime")]),
                duration_minutes: minutes,
                display_value: positive(maximum)
                    .filter(|n| *n > 0.)
                    .map(|n| format!("{percent:.0}% used · allowance {n:.0}")),
                ..Default::default()
            });
        }
        return Ok(rows);
    }
    let reset = |v: &Value| {
        wire_date(field(
            v,
            &[
                "nextRefreshTime",
                "resetTime",
                "periodEndTime",
                "billingCycleEnd",
                "billCycleEndTime",
                "expireTime",
                "expirationTime",
                "endTime",
                "validEndTime",
                "instanceEndTime",
                "EndTime",
                "cycleEndTime",
                "CycleEndTime",
                "nearestExpireDate",
                "NearestExpireDate",
            ],
        ))
    };
    let empty = frames
        .iter()
        .any(|v| count(field(v, &["TotalCount", "totalCount"])) == Some(0));
    for v in &frames {
        let Some(total) = positive(field(
            v,
            &[
                "totalQuota",
                "total_quota",
                "totalCredits",
                "totalCredit",
                "quota",
                "creditLimit",
                "creditsTotal",
                "monthlyTotalQuota",
                "amount",
                "totalValue",
                "TotalValue",
                "cycleTotalValue",
                "CycleTotalValue",
            ],
        )) else {
            continue;
        };
        if total == 0. && empty {
            status(&mut rows, "Token Plan", "No active subscription");
            break;
        }
        let left = positive(field(
            v,
            &[
                "remainingQuota",
                "remainQuota",
                "remainingCredits",
                "remainingCredit",
                "availableCredits",
                "balance",
                "remaining",
                "availableAmount",
                "remainAmount",
                "totalSurplusValue",
                "TotalSurplusValue",
                "surplusValue",
                "SurplusValue",
                "cycleSurplusValue",
                "CycleSurplusValue",
            ],
        ));
        let Some(used) = positive(field(
            v,
            &[
                "usedQuota",
                "used_quota",
                "usedCredits",
                "usedCredit",
                "consumedCredits",
                "usage",
                "used",
                "usedAmount",
                "consumeAmount",
                "usedValue",
                "UsedValue",
                "consumedValue",
                "ConsumedValue",
            ],
        ))
        .or_else(|| left.map(|n| (total - n).max(0.))) else {
            continue;
        };
        if total > 0. {
            rows.add(Window {
                id: "quota".into(),
                name: "Token Plan allowance".into(),
                duration_minutes: 43200,
                used_percent: ratio(Some(used), Some(total)).map(|n| n.min(100.)),
                resets_at: reset(v).or_else(|| frames.iter().find_map(|f| reset(f))),
                unit: Some("credits".into()),
                display_value: Some(format!("{used:.2} / {total:.2} credits")),
                ..Default::default()
            });
            break;
        }
    }
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_failure_or_conflicting_alias_is_never_a_valid_counter() {
        let mut root = json!({"code":200,"data":"{\"success\":false,\"errorCode\":\"NeedLogin\",\"per5HourPercentage\":0.2}"});
        expand(&mut root, 0, &mut 32768).unwrap();
        assert_eq!(validate(&root, false), Err(Failure::NeedsAuth));
        root["data"]["errorCode"] = json!("BailianGateway.Workspace.NotAuthorised");
        assert_eq!(validate(&root, false), Err(Failure::AccessDenied));
        let root = json!({"per5HourUsedQuota":1,"perFiveHourUsedQuota":2,"per5HourTotalQuota":10});
        assert!(matches!(
            coding(&root, Timestamp::UNIX_EPOCH),
            Err(Failure::Invalid)
        ));
    }
}
