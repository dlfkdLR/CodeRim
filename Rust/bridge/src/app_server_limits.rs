//! Project the selected official account/rateLimits/read result. The caller's
//! response selector has already checked ordinary JSON number/string spellings.
//! Platform text normalization, case conversion and final display order stay
//! with the host so the public labels and identities remain byte-compatible.
use crate::codex_quota::{Desktop, Slot};
use crate::json_compat::Object;
use serde::{
    Deserialize, Deserializer,
    de::{MapAccess, Visitor},
};
use serde_json::value::RawValue;
use std::{ffi::c_void, fmt, ptr, slice};

#[derive(Deserialize)]
struct Reply<'a> {
    #[serde(borrow)]
    id: Option<&'a RawValue>,
    #[serde(borrow)]
    error: Option<Object<ServerError<'a>>>,
    #[serde(borrow)]
    result: Option<Object<Limits<'a>>>,
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Limits<'a> {
    #[serde(borrow)]
    rate_limits_by_limit_id: Option<Groups<'a>>,
    #[serde(borrow)]
    rate_limits: Option<Object<Group<'a>>>,
    #[serde(borrow)]
    rate_limit_reset_credits: Option<Object<Credits<'a>>>,
}

struct Groups<'a>(Vec<(&'a str, Object<Group<'a>>)>);
impl<'de: 'a, 'a> Deserialize<'de> for Groups<'a> {
    fn deserialize<D: Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        struct ReadGroups;
        impl<'de> Visitor<'de> for ReadGroups {
            type Value = Groups<'de>;
            fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str("limit groups")
            }
            fn visit_map<A: MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
                let mut groups = Vec::new();
                while let Some(key) = map.next_key::<&str>()? {
                    if !key
                        .bytes()
                        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-'))
                    {
                        return Err(serde::de::Error::custom("Foundation group identity"));
                    }
                    groups.push((key, map.next_value()?));
                }
                groups.sort_unstable_by_key(|x| x.0);
                if groups.windows(2).any(|p| p[0].0 == p[1].0) {
                    return Err(serde::de::Error::custom("duplicate group"));
                }
                Ok(Groups(groups))
            }
        }
        d.deserialize_map(ReadGroups)
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Group<'a> {
    #[serde(borrow)]
    plan_type: Option<&'a str>,
    #[serde(borrow)]
    limit_name: Option<&'a str>,
    #[serde(borrow)]
    model_name: Option<&'a str>,
    #[serde(borrow)]
    primary: Option<Object<Window<'a>>>,
    #[serde(borrow)]
    secondary: Option<Object<Window<'a>>>,
}
#[derive(Default, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Window<'a> {
    #[serde(borrow)]
    window_duration_mins: Option<&'a RawValue>,
    #[serde(borrow)]
    used_percent: Option<&'a RawValue>,
    #[serde(borrow)]
    remaining_percent: Option<&'a RawValue>,
    #[serde(borrow)]
    resets_at: Option<&'a RawValue>,
}

fn present<'de, D: Deserializer<'de>>(d: D) -> Result<Option<&'de RawValue>, D::Error> {
    <&RawValue>::deserialize(d).map(Some)
}
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Credits<'a> {
    // NSNull in an earlier key suppresses all later aliases.
    #[serde(default, borrow, deserialize_with = "present")]
    available_count: Option<&'a RawValue>,
    #[serde(borrow)]
    count: Option<&'a RawValue>,
    #[serde(borrow)]
    unlimited: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    expires_at: Option<&'a RawValue>,
    #[serde(default, borrow, deserialize_with = "present")]
    expiry: Option<&'a RawValue>,
    #[serde(borrow)]
    resets_at: Option<&'a RawValue>,
}

#[derive(Deserialize)]
struct ServerError<'a> {
    #[serde(borrow)]
    message: Option<&'a str>,
}

fn number(raw: Option<&RawValue>) -> Option<f64> {
    raw?.get().parse::<f64>().ok().filter(|n| n.is_finite())
}
fn integer(raw: Option<&RawValue>) -> Option<i64> {
    let s = raw?.get();
    if let Ok(n) = s.parse::<i64>() {
        return Some(n);
    }
    let n = number(raw)?;
    ((i64::MIN as f64..-(i64::MIN as f64)).contains(&n) && n.fract() == 0.0).then_some(n as i64)
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Text {
    bytes: *const u8,
    count: usize,
}
impl From<Option<&str>> for Text {
    fn from(s: Option<&str>) -> Self {
        s.map_or(
            Self {
                bytes: ptr::null(),
                count: 0,
            },
            |s| Self {
                bytes: s.as_ptr(),
                count: s.len(),
            },
        )
    }
}
#[repr(C)]
pub struct QuotaWindow {
    group: Text,
    limit_name: Text,
    model_name: Text,
    duration: i64,
    used: f64,
    resets_at: f64,
}
#[repr(C)]
pub struct Summary {
    detail: Text,
    count: i64,
    expires: f64,
    status: u8,
    has_count: u8,
    unlimited: u8,
}
impl Summary {
    fn status(status: u8) -> Self {
        Self {
            detail: None.into(),
            count: 0,
            expires: f64::NAN,
            status,
            has_count: 0,
            unlimited: 0,
        }
    }
}

type Receive = unsafe extern "C" fn(*mut c_void, *const QuotaWindow);
fn project(line: &[u8], mut emit: impl FnMut(&QuotaWindow)) -> Option<Summary> {
    let Object(reply) = serde_json::from_slice::<Object<Reply>>(line).ok()?;
    if reply.id?.get() != "2" {
        return None;
    }
    if let Some(Object(error)) = reply.error {
        let mut result = Summary::status(3);
        result.detail = error.message.into();
        return Some(result);
    }
    let Some(Object(limits)) = reply.result else {
        return Some(Summary::status(2));
    };
    let mut out = Summary::status(1);
    if let Some(Object(c)) = limits.rate_limit_reset_credits {
        let count = integer(c.available_count.or(c.count));
        out.has_count = count.is_some().into();
        out.count = count.unwrap_or_default().max(0);
        out.unlimited = match c.unlimited.map(RawValue::get) {
            None | Some("false") => 0,
            Some("true") => 1,
            _ => return None,
        };
        out.expires = number(c.expires_at.or(c.expiry).or(c.resets_at)).unwrap_or(f64::NAN);
    }
    let Groups(mut groups) = limits
        .rate_limits_by_limit_id
        .unwrap_or_else(|| Groups(Vec::new()));
    // The official reply repeats one plan across its legacy view and groups.
    // Never attribute conflicting plans to a quota, or use them as identity.
    let mut plans = limits
        .rate_limits
        .iter()
        .chain(groups.iter().map(|(_, group)| group))
        .filter_map(|Object(g)| g.plan_type);
    if let Some(plan) = plans.next()
        && plans.all(|next| next == plan)
    {
        out.detail = Some(plan).into();
    }
    if groups.is_empty()
        && let Some(group) = limits.rate_limits
    {
        groups.push(("codex", group));
    }
    for (id, Object(g)) in groups {
        let mut pair = [g.primary, g.secondary].map(|window| {
            let w = window.map(|Object(w)| w).unwrap_or_default();
            Slot {
                duration: integer(w.window_duration_mins).unwrap_or(0),
                used: number(w.used_percent).unwrap_or(f64::NAN),
                remaining: number(w.remaining_percent).unwrap_or(f64::NAN),
                reset: number(w.resets_at).unwrap_or(f64::NAN),
            }
        });
        Desktop::Mac.normalize(&mut pair);
        for slot in pair.into_iter().filter(|s| s.duration != 0) {
            emit(&QuotaWindow {
                group: Some(id).into(),
                limit_name: g.limit_name.into(),
                model_name: g.model_name.into(),
                duration: slot.duration,
                used: slot.used,
                resets_at: slot.reset,
            });
        }
    }
    Some(out)
}

/// # Safety
/// Pass one readable, UTF-8 JSON line returned by cr_app_server_response.
/// Its selected numeric range is validated by the selector. Callback pointers
/// are transient; text borrows the input and must be consumed before release.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn cr_project_account_limits(
    data: *const u8,
    count: usize,
    ctx: *mut c_void,
    receive: Option<Receive>,
) -> Summary {
    let Some(receive) = receive else {
        return Summary::status(0);
    };
    if data.is_null() || count > 2_097_152 {
        return Summary::status(0);
    }
    let line = unsafe { slice::from_raw_parts(data, count) };
    project(line, |w| unsafe { receive(ctx, w) }).unwrap_or_else(|| Summary::status(0))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plan_is_scoped_to_the_selected_reply_and_preserves_the_abi() {
        #[cfg(target_pointer_width = "64")]
        assert_eq!(size_of::<Summary>(), 40);
        for (views, expected) in [
            (r#""rateLimits":{"planType":"pro"}"#, Some("pro")),
            (
                r#""rateLimitsByLimitId":{"a":{},"b":{"planType":"plus"}}"#,
                Some("plus"),
            ),
            (
                r#""rateLimits":{"planType":null},"rateLimitsByLimitId":{"a":{"planType":"prolite"}}"#,
                Some("prolite"),
            ),
            (
                r#""rateLimits":{"planType":"pro"},"rateLimitsByLimitId":{"a":{"planType":"pro"}}"#,
                Some("pro"),
            ),
            (
                r#""rateLimits":{"planType":"pro"},"rateLimitsByLimitId":{"a":{"planType":"plus"}}"#,
                None,
            ),
            (
                r#""rateLimitsByLimitId":{"a":{"planType":"pro"},"b":{"planType":"promax"}}"#,
                None,
            ),
            (r#""planType":"pro","rateLimits":{"planType":null}"#, None),
        ] {
            let input = format!(r#"{{"id":2,"result":{{{views}}}}}"#);
            let result = project(input.as_bytes(), |_| panic!("unexpected window")).unwrap();
            assert_eq!(result.status, 1);
            if let Some(plan) = expected {
                let offset = input.find(&format!("\"{plan}\"")).unwrap() + 1;
                assert_eq!(result.detail.bytes, input.as_bytes()[offset..].as_ptr());
                assert_eq!(result.detail.count, plan.len());
            } else {
                assert!(result.detail.bytes.is_null());
                assert_eq!(result.detail.count, 0);
            }
        }
    }
}
