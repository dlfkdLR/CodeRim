//! Minimal protobuf boundary for GetPlanStatus. Credential fields belong to
//! the selected account and never cross back into a public reading.
use crate::{
    Failure,
    http::{Client, key},
    value::*,
};
use prost::Message;

#[derive(Message)]
#[prost(skip_debug)]
struct PlanRequest {
    #[prost(string, tag = "1")]
    login: String,
    #[prost(bool, tag = "2")]
    include_usage: bool,
}

#[derive(Message)]
struct PlanResponse {
    #[prost(message, optional, tag = "1")]
    status: Option<PlanStatus>,
}
#[derive(Message)]
struct PlanStatus {
    #[prost(message, optional, tag = "1")]
    plan: Option<Plan>,
    #[prost(uint64, optional, tag = "14")]
    daily_remaining: Option<u64>,
    #[prost(uint64, optional, tag = "15")]
    weekly_remaining: Option<u64>,
    #[prost(uint64, optional, tag = "17")]
    daily_reset: Option<u64>,
    #[prost(uint64, optional, tag = "18")]
    weekly_reset: Option<u64>,
}
#[derive(Message)]
struct Plan {
    #[prost(string, optional, tag = "2")]
    name: Option<String>,
}

pub(super) fn account(raw: &str) -> Result<[String; 4], Failure> {
    let auth = crate::wire::parse(raw.as_bytes()).map_err(|_| Failure::NeedsAuth)?;
    let field = |names: &[&str]| {
        key(names
            .iter()
            .find_map(|s| auth[*s].as_str())
            .ok_or(Failure::NeedsAuth)?)
    };
    Ok([
        field(&["sessionToken", "devin_session_token", "devinSessionToken"])?.to_owned(),
        field(&["auth1Token", "devin_auth1_token", "devinAuth1Token"])?.to_owned(),
        field(&[
            "accountId",
            "accountID",
            "devin_account_id",
            "devinAccountId",
        ])?
        .to_owned(),
        field(&[
            "primaryOrgId",
            "primaryOrgID",
            "devin_primary_org_id",
            "devinPrimaryOrgId",
        ])?
        .to_owned(),
    ])
}

pub(super) async fn read(c: &Client<'_>) -> Result<Rows, Failure> {
    let [session, auth, account_id, organization] = account(c.required("token")?)?;
    let body = PlanRequest {
        login: session.to_owned(),
        include_usage: true,
    };
    let endpoint = concat!(
        "https://windsurf.com/_backend/",
        "exa.seat_management_pb.SeatManagementService/GetPlanStatus"
    );
    let request = c
        .post(endpoint)
        .header("Origin", "https://windsurf.com")
        .header("Referer", "https://windsurf.com/profile")
        .header("Connect-Protocol-Version", "1")
        .header("x-auth-token", &session)
        .header("x-devin-session-token", session)
        .header("x-devin-auth1-token", auth)
        .header("x-devin-account-id", account_id)
        .header("x-devin-primary-org-id", organization)
        .header("Content-Type", "application/proto")
        .body(body.encode_to_vec());
    let reply = c.send(request).await?.checked()?;
    if reply.bytes.len() > 2 * 1024 * 1024 {
        return Err(Failure::Invalid);
    }
    let status = PlanResponse::decode(&reply.bytes[..])
        .map_err(|_| Failure::Invalid)?
        .status
        .ok_or(Failure::Invalid)?;
    let mut rows = Rows {
        plan: status.plan.and_then(|p| p.name),
        ..Default::default()
    };
    for (key, name, remaining, reset, minutes) in [
        (
            "daily",
            "Daily",
            status.daily_remaining,
            status.daily_reset,
            1440,
        ),
        (
            "weekly",
            "Weekly",
            status.weekly_remaining,
            status.weekly_reset,
            10080,
        ),
    ] {
        let percent = remaining.filter(|n| *n <= 100).map(|n| (100 - n) as f64);
        rows.percent(
            key,
            name,
            percent,
            reset.filter(|n| *n > 0).and_then(|n| epoch(n as f64)),
            minutes,
        );
    }
    Ok(rows)
}
