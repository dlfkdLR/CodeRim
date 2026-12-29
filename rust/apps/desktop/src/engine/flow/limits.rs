//! Cross-check the actual 68 adapter projections and the two local readers.
//! Run after the isolated AppKit flow, never during a production launch.
use super::*;
use coderim_presentation::notch::{LimitKind, LimitVisibility};

pub(super) fn verify(app: &mut App) -> Result<()> {
    let snapshot = contract::read_snapshot(&app.paths.root.join("projections.json"), Profile::Mac)?;
    let old_prefs = app.prefs.clone();
    let old_section = app.section;
    let old_selection = app.selected.take();
    let mut full = BTreeMap::new();
    app.section = Section::Providers;
    app.prefs.visible = true;
    for provider in snapshot.providers {
        let id = provider.id.clone();
        app.prefs.connect(&id)?;
        let mut service = Service::new(&id, &app.prefs.monitors[&id].scope(), Profile::Mac)
            .ok_or("Unknown test provider")?;
        service.provider = provider;
        app.services.insert(id, service);
    }
    let ids = app.prefs.ordered.clone();
    if ids.len() != 70 {
        return Err("Missing catalog projections".into());
    }
    for ko in [false, true] {
        app.prefs.ko = ko;
        for (extra, private, expected) in [
            (true, false, (181, 0, 0, 0)),
            (false, false, (70, 0, 0, 0)),
            (true, true, (181, 64, 35, 8)),
            (false, true, (70, 11, 11, 11)),
        ] {
            app.prefs.show_extra = extra;
            app.prefs.privacy = private;
            let (mut total, mut masked, mut affected, mut fully) = (0, 0, 0, 0);
            for id in &ids {
                app.prefs.ordered = vec![id.clone()];
                app.selected = Some(id.clone());
                let view = app.render();
                let ring = view.rings.first().ok_or("No catalog ring")?;
                let card = &ring.card;
                let limits = &card.limits;
                if ring.id != *id
                    || limits.is_empty()
                    || !extra && limits.len() != 1
                    || private
                        && (card.account.is_some() || card.plan.is_some() || card.extra.is_some())
                    || contract::provider(id).is_some_and(|d| d.paid) && card.refresh.is_some()
                {
                    return Err(format!("Invalid card state for {id}").into());
                }
                let mut detail = view.rows.iter();
                let mut hidden = 0;
                for (index, entry) in limits.iter().enumerate() {
                    let title = entry
                        .group
                        .as_ref()
                        .map_or_else(|| entry.name.clone(), |g| format!("{g} · {}", entry.name));
                    if detail
                        .find(|row| row.action.is_none() && row.title == title)
                        .is_none_or(|r| !r.detail.starts_with(&entry.reading))
                        || entry.reading.is_empty()
                        || entry.reading == "—"
                        || (!extra && entry.kind != LimitKind::Headline)
                    {
                        return Err(format!(
                            "Card and detail disagree for {id}, extra={extra}, privacy={private}"
                        )
                        .into());
                    }
                    if private && (entry.group.is_some() || !entry.id.starts_with("limit-")) {
                        return Err(format!("Private identifier escaped for {id}").into());
                    }
                    if entry.visibility == LimitVisibility::Hidden {
                        let label = if ko {
                            "화면 공유 중 숨김"
                        } else {
                            "Hidden during screen sharing"
                        };
                        if entry.reading != label
                            || !private
                            || entry.used_percent.is_some()
                            || entry.kind == LimitKind::Headline && card.quantity.is_some()
                        {
                            return Err(format!("Missing privacy explanation for {id}").into());
                        }
                        hidden += 1;
                    }
                    if extra {
                        let key = (id.clone(), index);
                        if !private && !ko {
                            full.insert(key, json!({"provider":id, "index":index+1,"id":entry.id,
                                "kind":format!("{:?}",entry.kind), "en":entry.reading, "label_en":title}));
                        } else {
                            let row = full.get_mut(&key).ok_or("Missing public reading")?;
                            if row["kind"] != format!("{:?}", entry.kind) {
                                return Err(format!("Changed classification for {id}").into());
                            }
                            if private {
                                let hidden = entry.visibility == LimitVisibility::Hidden;
                                if ko && row["hidden"] != hidden {
                                    return Err(format!("Inconsistent redaction for {id}").into());
                                }
                                row["hidden"] = json!(hidden);
                            } else {
                                if row["id"] != entry.id {
                                    return Err(format!("Reordered reading for {id}").into());
                                }
                                row["ko"] = json!(entry.reading);
                                row["label_ko"] = json!(title);
                            }
                        }
                    }
                }
                total += limits.len();
                masked += hidden;
                affected += usize::from(hidden > 0);
                fully += usize::from(hidden == limits.len());
            }
            let observed = (total, masked, affected, fully);
            if observed != expected {
                return Err(format!(
                    "extra={extra}, private={private}, got {observed:?}, expected {expected:?}"
                )
                .into());
            }
        }
    }
    fs::write(
        app.paths.root.join("limit-kinds.json"),
        serde_json::to_vec_pretty(&full.into_values().collect::<Vec<_>>())?,
    )?;
    app.prefs = old_prefs;
    app.selected = old_selection;
    app.section = old_section;
    app.services.retain(|id, _| app.prefs.ordered.contains(id));
    println!(
        "PASS 70 providers × 2 languages × 4 privacy/extra states, 181 readings, 64 hidden (35 providers, 8 fully), 70 retained (11 hidden)"
    );
    Ok(())
}
