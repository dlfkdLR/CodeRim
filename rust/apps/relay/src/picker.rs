//! Display one desktop at a time. Picker v1 uses flat pages. A phone must
//! explicitly opt in before receiving the v2 quick list or grouped catalog.
use crate::{
    INTERNAL, INVALID, Result, Store, array, model, number, remove, require, safe_integer, string,
    yes,
};
use serde_json::{Value, json};

pub fn eligible<'a>(device: &'a Value, prefs: &Value) -> Vec<&'a Value> {
    let ids = array(&prefs["providerIDs"]);
    array(&device["snapshot"]["providers"])
        .iter()
        .filter(|p| ids.is_empty() || ids.contains(&p["id"]))
        .collect()
}

fn phase(device: &Value, id: &str, now: f64) -> Option<&'static str> {
    if !model::connected(device, now) {
        return None;
    }
    let sessions = array(&device["snapshot"]["sessions"]);
    ["waiting", "working"].into_iter().find(|&p| {
        sessions
            .iter()
            .any(|s| s["providerID"] == id && s["phase"] == p)
    })
}

pub fn label(provider: &Value) -> Value {
    json!({"id":provider["id"],"name":provider["name"]})
}

impl Store {
    /// The host provides the same ICU locale ordering as the previous Worker.
    /// It returns a permutation only, never additional catalog entries.
    pub fn order<'a>(&self, list: &[&'a Value], catalog: bool) -> Result<Vec<&'a Value>> {
        if list.len() < 2 {
            return Ok(list.to_vec());
        }
        let keys = list
            .iter()
            .map(|p| json!([p["name"], p["id"]]))
            .collect::<Vec<_>>();
        let order: Vec<usize> =
            serde_json::from_value(self.0.invoke("collate", json!([keys, catalog]))?)?;
        let mut visited = vec![false; list.len()];
        if list.len() != order.len() {
            return Err(INTERNAL);
        }
        order
            .into_iter()
            .map(|i| {
                let element = list.get(i).ok_or(INTERNAL)?;
                if visited[i] {
                    return Err(INTERNAL);
                }
                visited[i] = true;
                Ok(*element)
            })
            .collect()
    }

    fn catalog(
        &self,
        device: &Value,
        list: &[&Value],
        view: &Value,
        current: &Value,
        now: f64,
    ) -> Result<Value> {
        let history = &view["providerHistory"][string(&device["id"])];
        let pinned = array(&history["pinned"])
            .iter()
            .filter(|id| list.iter().any(|p| p["id"] == **id))
            .collect::<Vec<_>>();
        let open = view["pickerMode"] == "all";
        let pinned_now = pinned.contains(&&current["id"]);
        let option = |p: &Value| {
            let mut option = label(p);
            option["isPinned"] = json!(pinned.contains(&&p["id"]));
            if let Some(phase) = phase(device, string(&p["id"]), now) {
                option["phase"] = json!(phase);
            }
            option
        };
        let mut result = json!({
            "mode":if open{"all"}else{"quick"},"groups":[],"canGoBack":open,
            "isCurrentPinned":pinned_now, "canPinCurrent":!current.is_null()&&(pinned_now||pinned.len()<3),
        });
        if !open {
            let mut active = list.to_vec();
            active.sort_by_key(|p| match phase(device, string(&p["id"]), now) {
                Some("waiting") => 0,
                Some("working") => 1,
                _ => 2,
            });
            let mut options: Vec<Value> = Vec::new();
            for id in pinned
                .iter()
                .copied()
                .chain(array(&history["recent"]))
                .chain(std::iter::once(&current["id"]))
                .chain(active.iter().map(|p| &p["id"]))
            {
                if !options.iter().any(|o| o["id"] == *id)
                    && let Some(provider) = list.iter().find(|p| p["id"] == *id)
                {
                    options.push(option(provider));
                    if options.len() == 3 {
                        break;
                    }
                }
            }
            result["options"] = Value::Array(options);
            return Ok(result);
        }
        let sorted = self.order(list, true)?;
        let mut catalog = sorted.as_slice();
        let path = array(&view["pickerPath"]);
        for step in path {
            if catalog.len() <= 3 {
                break;
            }
            let index = step.as_u64().filter(|n| *n < 3).ok_or(INTERNAL)? as usize;
            catalog = catalog
                .chunks(catalog.len().div_ceil(3))
                .nth(index)
                .unwrap_or_default();
        }
        if catalog.len() > 3 {
            result["options"] = json!([]);
            result["groups"]=Value::Array(catalog.chunks(catalog.len().div_ceil(3)).enumerate().map(|(index,chunk)|{
                let id=path.iter().map(Value::to_string).chain(std::iter::once(index.to_string())).collect::<Vec<_>>().join(".");
                json!({"id":id,"firstName":chunk[0]["name"],"lastName":chunk[chunk.len()-1]["name"],"count":chunk.len()})
            }).collect());
        } else {
            result["options"] = Value::Array(catalog.iter().map(|p| option(p)).collect());
        }
        Ok(result)
    }

    pub fn desktop(
        &self,
        devices: &[Value],
        prefs: &Value,
        view: &Value,
        now: f64,
    ) -> Result<Value> {
        let selected = devices
            .iter()
            .position(|d| d["id"] == view["deviceID"])
            .or_else(|| devices.iter().position(|d| model::connected(d, now)))
            .unwrap_or_default();
        let device = devices.get(selected).unwrap_or(&Value::Null);
        let list = eligible(device, prefs);
        let index = list
            .iter()
            .position(|p| p["id"] == view["providerID"])
            .unwrap_or_default();
        let provider = list.get(index).copied().unwrap_or(&Value::Null);
        let ids = if list.is_empty() {
            json!([])
        } else {
            json!([provider["id"]])
        };
        let mut state = model::content(
            &device["snapshot"],
            &json!({"providerIDs":ids}),
            number(&device["receivedAt"]),
            now,
            model::online_window(device),
        );
        state["focus"] = json!({
            "deviceID":string(&device["id"]),"deviceName":device["name"].as_str().unwrap_or("No device"),
            "platform":device["platform"].as_str().unwrap_or("macOS"),
            "deviceIndex":if devices.is_empty(){0}else{selected+1},"deviceCount":devices.len(),
            "providerIndex":if list.is_empty(){0}else{index+1},"providerCount":list.len()
        });
        let page_count = list.len().div_ceil(3);
        let same = view["deviceID"] == device["id"];
        let page = view["pickerPage"]
            .as_u64()
            .filter(|_| same)
            .unwrap_or((index / 3) as u64)
            .min(page_count.saturating_sub(1) as u64) as usize;
        let options = list
            .iter()
            .skip(page * 3)
            .take(3)
            .map(|v| label(v))
            .collect::<Vec<_>>();
        let mut picker = json!({"isOpen":yes(&view["pickerOpen"])&&same&&list.len()>1,"page":page,"pageCount":page_count,"options":options});
        if view["pickerVersion"] == 2 && view["pickerMode"] != "legacy" && !device.is_null() {
            let extra = self.catalog(
                device,
                &list,
                if same { view } else { &Value::Null },
                provider,
                now,
            )?;
            picker
                .as_object_mut()
                .ok_or(INTERNAL)?
                .extend(extra.as_object().ok_or(INTERNAL)?.clone());
        }
        state["providerPicker"] = picker;
        state["viewRevision"] = json!(view["revision"].as_u64().unwrap_or_default());
        Ok(state)
    }
}

fn advance(
    devices: &[Value],
    view: &Value,
    device: &str,
    provider: &Value,
    remember: bool,
) -> Value {
    let mut history = json!({});
    for d in devices {
        let id = string(&d["id"]);
        let entry = &view["providerHistory"][id];
        if entry.is_object() {
            history[id] = entry.clone();
        }
    }
    if remember && provider.is_string() {
        let past = &view["providerHistory"][device];
        let recent = std::iter::once(provider)
            .chain(array(&past["recent"]).iter().filter(|p| *p != provider))
            .take(3)
            .collect::<Vec<_>>();
        history[device] = json!({"pinned":array(&past["pinned"]),"recent":recent});
    }
    let mut next = json!({
        "deviceID":device,"providerHistory":history,
        "revision":view["revision"].as_u64().unwrap_or_default().saturating_add(1),
    });
    if !provider.is_null() {
        next["providerID"] = provider.clone();
    }
    if let Some(version) = view.get("pickerVersion") {
        next["pickerVersion"] = version.clone();
    }
    next
}

fn remembered(device: &Value, prefs: &Value, view: &Value, provider: &Value) -> Value {
    let list = eligible(device, prefs);
    let recent = array(&view["providerHistory"][string(&device["id"])]["recent"]);
    recent
        .iter()
        .chain(std::iter::once(provider))
        .find(|id| list.iter().any(|p| p["id"] == **id))
        .cloned()
        .or_else(|| list.first().map(|p| p["id"].clone()))
        .unwrap_or_default()
}

/// Return None when the device navigated from a stale revision. The caller
/// serves the current screen without replaying the tap or changing storage.
pub fn navigate(
    store: &Store,
    devices: &[Value],
    prefs: &Value,
    view: &Value,
    body: &Value,
    now: f64,
) -> Result<Option<Value>> {
    let expected = body.get("expectedRevision");
    if expected.is_some_and(|n| !safe_integer(n)) {
        return Err(INVALID);
    }
    if expected.is_some_and(|n| number(n) != number(&view["revision"])) {
        return Ok(None);
    }
    let direct = body.get("providerID").is_some();
    let axis = string(&body["axis"]);
    let v2 = matches!(
        axis,
        "provider-all" | "provider-back" | "provider-group" | "provider-pin"
    );
    let select = axis == "device-select";
    if (direct && axis != "provider")
        || (body.get("deviceID").is_some() && !direct && !select)
        || body.get("pickerVersion").is_some_and(|v| *v != 2)
        || body
            .get("groupID")
            .is_some_and(|g| axis != "provider-group" || g.as_str().is_none_or(|s| s.len() > 16))
        || ((v2 || direct || select || body["pickerVersion"] == 2) && expected.is_none())
    {
        return Err(INVALID);
    }
    let current = store.desktop(devices, prefs, view, now)?;
    let focus = &current["focus"];
    let picker = &current["providerPicker"];
    let device = string(&focus["deviceID"]);
    let provider = &current["providers"][0]["id"];
    let active = devices
        .iter()
        .find(|d| d["id"] == device)
        .unwrap_or(&Value::Null);
    let list = eligible(active, prefs);
    if direct {
        require(
            body["providerID"].is_string() && body["deviceID"] == device,
            "display_changed",
        )?;
        require(
            list.iter().any(|p| p["id"] == body["providerID"]),
            "provider_unavailable",
        )?;
        return Ok(Some(advance(
            devices,
            view,
            device,
            &body["providerID"],
            true,
        )));
    }
    if select {
        let chosen = devices
            .iter()
            .find(|d| d["id"] == body["deviceID"] && string(&d["id"]).len() <= 64);
        let chosen = chosen.ok_or(crate::Error::new(400, "device_unavailable"))?;
        return Ok(Some(advance(
            devices,
            view,
            string(&chosen["id"]),
            &remembered(chosen, prefs, view, provider),
            false,
        )));
    }
    let delta = body["direction"]
        .as_i64()
        .filter(|n| *n == 1 || *n == -1)
        .ok_or(INVALID)?;
    let mut next = advance(devices, view, device, provider, false);
    let offset = |key: &str, len: usize| {
        (focus[key].as_i64().unwrap_or_default() - 1 + delta).rem_euclid(len as i64) as usize
    };
    match axis {
        "provider-picker" => {
            if body["pickerVersion"] == 2 {
                next["pickerVersion"] = json!(2);
            } else {
                remove(&mut next, "pickerVersion");
            }
            next["pickerOpen"] = json!(!yes(&picker["isOpen"]));
            next["pickerMode"] = json!("quick");
            next["pickerPath"] = json!([]);
            next["pickerPage"] = json!(
                focus["providerIndex"]
                    .as_u64()
                    .unwrap_or_default()
                    .saturating_sub(1)
                    / 3
            );
        }
        "provider-page" => {
            require(yes(&picker["isOpen"]), "picker_closed")?;
            let max = picker["pageCount"]
                .as_i64()
                .ok_or(INTERNAL)?
                .saturating_sub(1)
                .max(0);
            next["pickerOpen"] = json!(true);
            next["pickerMode"] = json!("legacy");
            next["pickerPage"] =
                json!((picker["page"].as_i64().unwrap_or_default() + delta).clamp(0, max));
        }
        "device" => {
            if !devices.is_empty() {
                let d = &devices[offset("deviceIndex", devices.len())];
                next = advance(
                    devices,
                    view,
                    string(&d["id"]),
                    &remembered(d, prefs, view, provider),
                    false,
                );
            }
        }
        "provider" => {
            if !list.is_empty() {
                next = advance(
                    devices,
                    view,
                    device,
                    &list[offset("providerIndex", list.len())]["id"],
                    true,
                );
            }
        }
        _ if v2 => {
            require(
                yes(&picker["isOpen"]) && view["pickerVersion"] == 2,
                "picker_closed",
            )?;
            let mut path = array(&view["pickerPath"]).to_vec();
            next["pickerOpen"] = json!(true);
            next["pickerMode"] = view["pickerMode"].clone();
            match axis {
                "provider-all" => {
                    next["pickerMode"] = json!("all");
                    path.clear();
                }
                "provider-back" => {
                    next["pickerMode"] = json!(if path.is_empty() { "quick" } else { "all" });
                    path.pop();
                }
                "provider-group" => {
                    require(
                        array(&picker["groups"])
                            .iter()
                            .any(|g| g["id"] == body["groupID"]),
                        "group_unavailable",
                    )?;
                    next["pickerMode"] = json!("all");
                    path = string(&body["groupID"])
                        .split('.')
                        .map(|s| s.parse::<u64>().map(Value::from).map_err(|_| INVALID))
                        .collect::<Result<Vec<_>>>()?;
                }
                _ => {
                    require(provider.is_string(), "provider_unavailable")?;
                    let history = &view["providerHistory"][device];
                    let mut pinned = array(&history["pinned"])
                        .iter()
                        .filter(|id| list.iter().any(|p| p["id"] == **id))
                        .collect::<Vec<_>>();
                    if pinned.contains(&provider) {
                        pinned.retain(|id| *id != provider);
                    } else {
                        require(pinned.len() < 3, "pin_limit")?;
                        pinned.push(provider);
                    }
                    next["providerHistory"][device] =
                        json!({"recent":array(&history["recent"]),"pinned":pinned});
                }
            }
            next["pickerPath"] = Value::Array(path);
        }
        _ => return Err(INVALID),
    }
    Ok(Some(next))
}
