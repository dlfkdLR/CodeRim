//! A controller handle identifies one native iPhone model. HTTP, Keychain and
//! ActivityKit stay outside this boundary. Rust owns each transition, its
//! request serial, the response/version checks and the display projection.
use coderim_mobile::{
    Activity, Command, Context, Controller, Credential, Dispatch, Error, Intent, Notice,
    PairingLink, Reply,
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::{
    LazyLock, Mutex,
    atomic::{AtomicU64, Ordering},
};

use crate::{
    Status,
    live::{Locale, card, choices, text},
};

static CONTROLLERS: LazyLock<Mutex<HashMap<u64, Controller>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static SERIAL: AtomicU64 = AtomicU64::new(1);

fn request<T: serde::de::DeserializeOwned>(data: &[u8]) -> Result<T, Status> {
    serde_json::from_slice(data).map_err(|_| Status::InvalidRequest)
}
fn encode(value: Value) -> Result<Vec<u8>, Status> {
    serde_json::to_vec(&value).map_err(|_| Status::Failed)
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase")]
enum Event {
    Open,
    Close,
    Begin { intent: Intent },
    Received { id: u64, status: u16 },
    Saved { id: u64, success: bool },
}
#[derive(Deserialize)]
struct Session {
    #[serde(default)]
    session: u64,
    #[serde(default)]
    korean: bool,
    #[serde(default)]
    context: Context,
    #[serde(flatten)]
    event: Event,
}

fn message(l: Locale, notice: &Notice) -> String {
    match notice {
        Notice::Connected(name) => {
            let name = text(name, 32);
            return if l.0 {
                format!("{name} 연결 완료")
            } else {
                format!("Connected to {name}.")
            };
        }
        Notice::PairingExpired => l.t(
            "That code expired. Show a new code on the computer you want to add. Your current connection is unchanged.",
            "코드가 만료됐습니다. 추가할 컴퓨터에서 새 코드를 표시하세요. 기존 연결은 유지됩니다.",
        ),
        Notice::StorageNotCleared => l.t(
            "Could not remove the saved connection. Unlock the iPhone and retry before leaving CodeRim.",
            "저장된 연결을 지우지 못했습니다. iPhone을 잠금 해제하고 앱을 닫기 전에 다시 시도하세요.",
        ),
        Notice::SignedOutOffline => l.t(
            "Signed out here. The relay could not confirm sign-out.",
            "이 기기에서 로그아웃했습니다. 릴레이에서 종료 여부를 확인하지 못했습니다.",
        ),
        Notice::StoppedOffline => l.t(
            "Stopped on this iPhone. Reconnect to confirm on the relay.",
            "이 iPhone에서 중지했습니다. 다시 연결해 릴레이 상태를 확인하세요.",
        ),
        Notice::ActivityPermission => l.t(
            "Allow Live Activities for CodeRim in Settings.",
            "설정에서 CodeRim의 실시간 현황을 허용하세요.",
        ),
        Notice::Error(e) => match e {
            Error::Origin | Error::Pairing => l.t(
                "That is not a CodeRim pairing code.",
                "CodeRim 연결 코드가 아닙니다.",
            ),
            Error::Expired => l.t(
                "Connection expired. Show a new code on the computer.",
                "연결이 만료됐습니다. 컴퓨터에서 새 코드를 표시하세요.",
            ),
            Error::Offline => l.t(
                "Relay unavailable. Check your connection.",
                "릴레이에 연결할 수 없습니다. 네트워크를 확인하세요.",
            ),
            Error::Rejected(503) => l.t(
                "Pairing is paused until 00:00 UTC.",
                "UTC 자정까지 새 연결이 일시 중지됐습니다.",
            ),
            Error::Rejected(409) => l.t(
                "This code was already used. Show a new code.",
                "이미 사용한 코드입니다. 새 코드를 표시하세요.",
            ),
            Error::Rejected(429) => l.t(
                "Too many requests. Try again shortly.",
                "요청이 많습니다. 잠시 후 다시 시도하세요.",
            ),
            Error::Rejected(403) => l.t(
                "This device cannot perform that action.",
                "이 기기에서는 실행할 수 없는 작업입니다.",
            ),
            Error::Storage => l.t(
                "Could not save the connection to Keychain.",
                "키체인에 연결 정보를 저장하지 못했습니다.",
            ),
            Error::Selection => l.t(
                "Review your selection. Keep at least one provider enabled.",
                "선택을 확인하세요. 서비스는 한 개 이상 남겨야 합니다.",
            ),
            Error::Busy | Error::Cancelled => l.t(
                "This request has ended. Try again.",
                "요청이 종료됐습니다. 다시 시도하세요.",
            ),
            Error::TooLarge | Error::Invalid | Error::Rejected(_) => l.t(
                "The relay could not complete this request.",
                "릴레이가 요청을 처리하지 못했습니다.",
            ),
        },
    }
    .into()
}

/// Hosts serialize Begin/Saved/Received calls and execute one returned work
/// item at a time. These calls are synchronous to make commits non-cancellable.
pub(super) fn controller(options: &[u8], body: &[u8]) -> Result<Vec<u8>, Status> {
    let Session {
        session,
        korean,
        context: cx,
        event,
    } = request(options)?;
    if let Some(state) = &cx.island {
        state.validate().map_err(|_| Status::InvalidRequest)?;
    }
    let l = Locale(korean);
    let mut models = CONTROLLERS.lock().map_err(|_| Status::Failed)?;
    if matches!(event, Event::Open) {
        if models.len() >= 16 {
            return Err(Status::Failed);
        }
        let id = SERIAL.fetch_add(1, Ordering::Relaxed);
        if id == 0 || models.contains_key(&id) {
            return Err(Status::Failed);
        }
        models.insert(id, Controller::default());
        return encode(json!({"session":id}));
    }
    if matches!(event, Event::Close) {
        models.remove(&session).ok_or(Status::InvalidHandle)?;
        return encode(json!({"closed":true}));
    }
    let model = models.get_mut(&session).ok_or(Status::InvalidHandle)?;
    let work = match event {
        Event::Open | Event::Close => return Err(Status::InvalidRequest),
        Event::Begin { intent } => model.begin(intent, &cx),
        Event::Saved { id, success } => model.saved(id, success),
        Event::Received { id, status } => model.received(id, status, body, &cx),
    };
    let (work, error) = match work {
        Ok(work) => (work, None),
        Err(Error::Cancelled | Error::Busy) => return Err(Status::InvalidHandle),
        Err(error) => (Dispatch::default(), Some(Notice::Error(error))),
    };
    let notice = error.as_ref().or(model.notice());
    let c = model.credential();
    let response = model.response();
    let state = response.map(|s| &s.state);
    let view = state.map(|state| card(state, cx.now, model.offline(), l));
    let screen = json!({
        "connectionID":c.map(Credential::connection_id),"origin":c.map(|c|c.endpoint().as_str()),
        "notice":notice.map(|n|message(l,n)), "warning":notice.is_some_and(|n|!matches!(n,Notice::Connected(_))),
        "relayNotice":response.and_then(|r|r.notice.as_deref()).map(|n|text(n,256)),
        "permitted":cx.permitted, "refreshSeconds":model.refresh_seconds(),
        "suppressed":model.activity_suppressed(),
        "needsRemoval":model.needs_removal(),
        "push":cx.supports_push && cx.permitted && response.is_some_and(|r|r.push_configured.unwrap_or(false)),
        "offline":model.offline(),"lastRefresh":model.last_refresh(),
        "choices":response.map(choices),"card":view,"state":state,
    });
    encode(json!({"work":work,"screen":screen,"activityRecord":model.activity_record()}))
}

#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "camelCase", deny_unknown_fields)]
enum Direct {
    Validate {
        payload: String,
    },
    Prepare {
        stored: String,
        #[serde(rename = "connectionID")]
        connection_id: String,
        command: Command,
    },
    Receive {
        command: Command,
        status: u16,
        #[serde(default)]
        attempt: usize,
        #[serde(default)]
        previous: Option<Box<Activity>>,
    },
    Card {
        now: f64,
        korean: bool,
        stale: bool,
    },
}

fn allowed(command: &Command) -> Result<(), Status> {
    if !matches!(
        command,
        Command::Navigate { .. }
            | Command::Register { .. }
            | Command::StartToken { .. }
            | Command::ForgetStartToken
    ) {
        return Err(Status::InvalidRequest);
    }
    Ok(())
}

pub(super) fn direct(options: &[u8], body: &[u8]) -> Result<Vec<u8>, Status> {
    let direct: Direct = request(options)?;
    match direct {
        Direct::Validate { payload } => {
            encode(json!({"valid":PairingLink::parse(&payload).is_ok()}))
        }
        Direct::Prepare {
            stored,
            connection_id,
            command,
        } => {
            allowed(&command)?;
            let account = Credential::from_storage(&stored).map_err(|_| Status::InvalidRequest)?;
            if connection_id != account.connection_id() {
                return Err(Status::InvalidHandle);
            }
            let call = command
                .prepare(Some(&account))
                .map_err(|_| Status::InvalidRequest)?;
            encode(json!(call))
        }
        Direct::Receive {
            command,
            status,
            attempt,
            previous,
        } => {
            allowed(&command)?;
            match command.receive(status, body) {
                Ok(Reply::Updated { response }) => {
                    let accepted = previous
                        .as_ref()
                        .is_none_or(|value| response.state.supersedes(value));
                    encode(json!({"accepted":accepted,"state":accepted.then_some(response.state)}))
                }
                Ok(Reply::Done) => encode(json!({"accepted":true})),
                _ => encode(json!({"accepted":false,
                    "retryAfter":command.registration_retry_after(attempt, status)})),
            }
        }
        Direct::Card { now, korean, stale } => {
            let state: Activity = request(body)?;
            state.validate().map_err(|_| Status::InvalidRequest)?;
            encode(card(&state, now, stale, Locale(korean)))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn delay(starter: bool, status: u16, attempt: Option<usize>) -> Option<u64> {
        let token = "ab".repeat(32);
        let command = if starter {
            json!({"kind":"startToken","pushToken":token})
        } else {
            json!({"kind":"register","activityID":"fixture","pushToken":token})
        };
        let mut event = json!({"action":"receive","command":command,"status":status});
        if let Some(attempt) = attempt {
            event["attempt"] = attempt.into();
        }
        let reply = direct(&serde_json::to_vec(&event).unwrap(), br#"{"ok":true}"#).unwrap();
        let result: Value = serde_json::from_slice(&reply).unwrap();
        assert_eq!(result["accepted"], status == 200);
        result["retryAfter"].as_u64()
    }

    #[test]
    fn push_registration_has_a_finite_budget_and_respects_relay_capacity() {
        assert_eq!(delay(true, 0, None), Some(5));
        for (starter, waits) in [(true, vec![5, 30, 120]), (false, vec![2, 5, 15, 30, 60])] {
            for (attempt, wait) in waits.iter().copied().enumerate() {
                for code in [0, 408, 500, 502, 504] {
                    assert_eq!(delay(starter, code, Some(attempt)), Some(wait));
                }
                for code in [429, 503] {
                    assert_eq!(delay(starter, code, Some(attempt)), Some(wait.max(60)));
                }
            }
            for code in [0, 429, 500] {
                assert_eq!(delay(starter, code, Some(waits.len())), None);
            }
            for code in [200, 400, 401, 403, 404, 413] {
                assert_eq!(delay(starter, code, None), None);
            }
        }
    }
}
