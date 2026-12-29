//! Explicit, isolated application smoke flow. This entry point never uses the
//! production provider dispatcher, user home folder or system credential store.
use super::*;
use coderim_contracts::{Period, Window};
use coderim_runtime::vault::VaultError;
use serde_json::json;

mod limits;

struct Empty;
impl Vault for Empty {
    fn load(&self, _: &str, _: &str) -> std::result::Result<String, VaultError> {
        Err(VaultError::Missing)
    }
    fn store(&self, _: &str, _: &str, _: &str) -> std::result::Result<(), VaultError> {
        Err(VaultError::Unavailable)
    }
    fn remove(&self, _: &str, _: &str) -> std::result::Result<(), VaultError> {
        Err(VaultError::Unavailable)
    }
}

fn reading(request: &providers::Request) -> std::result::Result<Provider, Failure> {
    let used = match request.id.as_str() {
        "codex" => 60.,
        "claude" => 35.,
        _ => {
            let descriptor = contract::provider(&request.id).ok_or(Failure::Invalid)?;
            if descriptor.paid != request.allow_paid {
                return Err(Failure::PaidConsent);
            }
            let snapshot = contract::read_snapshot(
                &request.data_root.join("projections.json"),
                request.profile,
            )
            .map_err(|_| Failure::Invalid)?;
            let mut value = snapshot
                .providers
                .into_iter()
                .find(|row| row.id == request.id)
                .ok_or(Failure::Invalid)?;
            // Only the test clock changes. Units, counts, periods and plan remain the adapter's output.
            value.limits.updated_at = Some(Timestamp::now());
            return Ok(value);
        }
    };
    let mut row = Provider::new(&request.id, true).ok_or(Failure::Invalid)?;
    let now = Timestamp::now();
    row.limits.state = State::Ready;
    row.limits.updated_at = Some(now);
    row.plan = Some("Synthetic local test".into());
    row.limits.windows.push(Window {
        id: "primary".into(),
        name: "5h".into(),
        used_percent: Some(used),
        duration_minutes: 300,
        resets_at: Timestamp::from_second(now.as_second() + 10800).ok(),
        ..Window::default()
    });
    Ok(row)
}

fn seed(root: PathBuf, profile: Profile) -> Result<Paths> {
    if !root.is_absolute() {
        return Err("Expected a new, absolute test directory".into());
    }
    fs::create_dir(&root)?;
    let home = root.join("fixture");
    let paths = Paths {
        snapshot: root.join("snapshot.json"),
        helpers: home.join("empty"),
        codex: home.join("codex"),
        claude: home.join("claude"),
        home,
        profile,
        root,
    };
    let now = Timestamp::now().to_string();
    let sessions = paths.codex.join("sessions");
    let projects = paths.claude.join("projects").join("Example");
    fs::create_dir_all(&sessions)?;
    fs::create_dir_all(&projects)?;
    let u = json!({"input_tokens":1000,"cached_input_tokens":400,"output_tokens":200});
    let first = json!({"type":"session_meta","timestamp":now,"payload":{"id":"d1aee0d6-99fc-4ea7-b264-8fd2eaec9a1e","cwd":"/synthetic/Orion","model":"gpt-5.5"}});
    let use_row = json!({"type":"event_msg","timestamp":now,"payload":{"type":"token_count","info":{"last_token_usage":u,"total_token_usage":u}}});
    let user = json!({"type":"response_item","timestamp":now,"payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"Synthetic flow"}]}});
    let tool = json!({"type":"response_item","timestamp":now,"payload":{"type":"function_call","call_id":"one-synthetic-tool","name":"exec_command","arguments":json!({"cmd":"read /synthetic/skills/local-example/SKILL.md"}).to_string()}});
    let work = json!({"type":"event_msg","timestamp":now,"payload":{"type":"task_started"}});
    fs::write(
        sessions.join("live.jsonl"),
        format!("{first}\n{work}\n{user}\n{tool}\n{use_row}\n"),
    )?;
    let response = json!({"type":"assistant","timestamp":now,"sessionId":"claude-sample","cwd":"/synthetic/Lyra","message":{"id":"claude-reply","role":"assistant","model":"claude-sonnet-4-6","usage":{"input_tokens":130,"cache_read_input_tokens":40,"cache_creation_input_tokens":10,"output_tokens":20}}});
    fs::write(
        projects.join("claude-sample.jsonl"),
        format!("{response}\n"),
    )?;
    Ok(paths)
}
fn settle(app: &mut App) -> Result<()> {
    let deadline = Instant::now() + Duration::from_secs(15);
    while app.query_job.busy()
        || app.activity.job.busy()
        || app
            .services
            .values()
            .any(|s| s.busy() || s.local_job.busy())
    {
        let event = app
            .results
            .recv_timeout(deadline.saturating_duration_since(Instant::now()))?;
        app.complete(event)?;
    }
    Ok(())
}
fn transition(app: &mut App, action: Action) -> Result<DesktopState> {
    let cancel = action == Action::Connect("codex".into());
    app.dispatch(action)?;
    if !cancel {
        settle(app)?;
        app.scan_activity();
        settle(app)?;
    }
    Ok(app.render())
}

#[cfg(target_os = "macos")]
mod matrix;
#[cfg(target_os = "macos")]
pub(crate) use matrix::layout;

pub(crate) fn exercise(
    root: PathBuf,
    profile: Profile,
    catalog: Option<PathBuf>,
    drive: impl FnOnce(
        DesktopState,
        &[Action],
        &mut dyn FnMut(Action) -> std::result::Result<DesktopState, String>,
    ) -> std::result::Result<(), String>,
) -> Result<()> {
    let paths = seed(root, profile)?;
    let (wake, _) = mpsc::channel();
    let mut app = App::open(paths.clone(), wake, Some(Arc::new(Empty)), reading)?;
    app.prefs.ko = false;
    app.prefs.cadence = Cadence::Manual;
    app.effect = None;
    app.start();
    // The picker flow begins after onboarding. The layout flow separately
    // captures the real General page on a clean Mac installation.
    if profile == Profile::Mac {
        app.dispatch(Action::OpenSection(Section::Providers))?;
    }
    let mut steps = Vec::new();
    let mut verified = Vec::new();
    if let Some(input) = catalog {
        let snapshot = contract::read_snapshot(&input, profile)?;
        if snapshot.providers.len() != 68 {
            return Err("Expected 68 supplemental adapter projections".into());
        }
        contract::write_snapshot(&paths.root.join("projections.json"), &snapshot, profile)?;
        app.prefs.thresholds = false;
        app.prefs.show_extra = true;
        app.prefs.show_credits = true;
        for descriptor in contract::catalog()
            .iter()
            .filter(|d| local_source(&d.id).is_none())
        {
            let id = &descriptor.id;
            steps.push(Action::SelectProvider(id.clone()));
            steps.push(Action::Connect(id.clone()));
            if descriptor.paid {
                steps.push(Action::Command("paid".into()));
                steps.push(Action::Command("confirm".into()));
            }
            steps.push(Action::Disconnect(id.clone()));
            steps.push(Action::OpenSection(Section::Providers));
        }
    }
    app.prefs.save(&app.paths.root)?;
    let extended = !steps.is_empty();
    steps.extend([
        Action::SelectProvider("codex".into()),
        Action::Connect("codex".into()),
        Action::Command("halt".into()),
        Action::Command("retry".into()),
        Action::OpenSection(Section::Providers),
        Action::SelectProvider("claude".into()),
        Action::Connect("claude".into()),
        Action::OpenSection(Section::Usage),
    ]);
    // Drive the exact period, series, drill-down and chart controls which
    // a user sees. The active source is deliberately changed twice.
    let usage_steps: &[&str] = if profile == Profile::Mac {
        &[
            "source/codex",
            "usage/group/model",
            "usage/group/tokens",
            "usage/range/30",
            "usage/activity/tools/day/29",
            "usage/activity/tools/series/0",
            "usage/activity/skills/day/29",
            "usage/activity/messages/day/29",
            "usage/range/all",
            "usage/interval/auto",
            "usage/interval/calendar",
            "usage/range/7",
            "bucket/6",
            "usage/clear-date",
            "usage/overview",
            "usage/open/today",
            "usage/range/week",
            "usage/range/month",
            "usage/back",
            "usage/limits",
            "usage/analytics",
            "source/claude",
        ]
    } else {
        &[
            "source/codex",
            "range/today",
            "range/week",
            "range/month",
            "range/lifetime",
            "range/30",
            "conversation/messages",
            "conversation/tools",
            "conversation/skills",
            "conversation/tokens",
            "dimension/project",
            "drill/0",
            "drill/0",
            "reset-filter",
            "range/7",
            "bucket/6",
            "reset-filter",
            "source/claude",
        ]
    };
    steps.extend(
        usage_steps
            .iter()
            .map(|name| Action::Command((*name).into())),
    );
    let mut position = 0;
    drive(app.render(), &steps, &mut |action| {
        if steps.get(position) != Some(&action) {
            return Err("Unexpected native action".into());
        }
        position += 1;
        if let Action::Disconnect(id) = &action {
            // The native control is reachable and the current model must describe
            // a reading from the same selected service in the CLI snapshot.
            let current = app.render();
            let snapshot =
                contract::read_snapshot(&paths.snapshot, profile).map_err(|e| e.to_string())?;
            let enabled: Vec<_> = snapshot.providers.iter().filter(|p| p.enabled).collect();
            let [item] = enabled.as_slice() else {
                return Err(format!("Unexpected provider count for {id}"));
            };
            let windows = &item.limits.windows;
            if current.rings.len() != 1
                || current.rings[0].id != *id
                || item.id != *id
                || windows.is_empty()
            {
                return Err(format!(
                    "Missing provider measurement for {id} in the native view or snapshot"
                ));
            }
            // Consume rows in order. Two currencies may share one title, and a
            // second reading must not accidentally pass on the first label.
            let ring = &current.rings[0];
            let mut rows = current.rows.iter();
            let mut details = Vec::new();
            for w in windows {
                let title = w
                    .group
                    .as_ref()
                    .map_or_else(|| w.name.clone(), |group| format!("{group} · {}", w.name));
                let row = rows
                    .find(|row| row.title == title && row.action.is_none())
                    .ok_or_else(|| format!("Missing detail for {id}"))?;
                if row.detail.is_empty()
                    || row.detail.starts_with('—')
                    || !ring.details.contains(&format!("{title} · {}", row.detail))
                {
                    return Err(format!(
                        "Missing reading in details or expanded ring for {id}"
                    ));
                }
                details.push(&row.detail);
            }
            verified.push(json!({
                "id":id, "windows":windows.len(), "state":item.limits.state.as_str(),
                "details":details, "summary":ring.detail
            }));
        }
        let check = if let Action::Command(name) = &action {
            match name.as_str() {
                "source/codex" | "range/7" | "conversation/tokens" | "drill/0" => {
                    Some((1200, None))
                }
                "conversation/messages" | "conversation/tools" | "conversation/skills" => {
                    Some((1, Some(30)))
                }
                "source/claude" => Some((200, Some(7))),
                _ => None,
            }
        } else {
            None
        };
        let next = transition(&mut app, action).map_err(|e| e.to_string())?;
        if let Some((total, length)) = check {
            let bars = &next.chart.as_ref().ok_or("Missing active series")?.bars;
            if bars.iter().map(|b| b.value).sum::<i64>() != total
                || length.is_some_and(|n| bars.len() != n)
            {
                return Err(format!("Incorrect series at native step {position}"));
            }
        }
        Ok(next)
    })?;
    let view = app.render();
    if position != steps.len()
        || view.section != Section::Usage
        || view.chart.is_none()
        || view.activity.is_empty()
        || view
            .rings
            .iter()
            .map(|r| r.used_percent)
            .collect::<Vec<_>>()
            != [Some(60.), Some(35.)]
        || !view.rows.iter().any(|row| row.detail == "200")
    {
        return Err("Incomplete native usage view".into());
    }
    if extended && profile == Profile::Mac {
        limits::verify(&mut app)?;
    }
    if !app.stop() {
        return Err("Worker shutdown failed".into());
    }
    drop(app);
    let snapshot = contract::read_snapshot(&paths.snapshot, profile)?;
    let values = snapshot
        .providers
        .iter()
        .filter_map(|v| {
            Some(
                v.local_usage
                    .as_ref()?
                    .totals
                    .get(&Period::AllTime)?
                    .total(),
            )
        })
        .collect::<Vec<_>>();
    if values != [1200, 200] {
        return Err("Published values differ from the synthetic inputs".into());
    }
    if extended {
        for provider in snapshot.providers.into_iter().filter(|p| p.enabled) {
            verified.push(json!({"id":provider.id,"windows":provider.limits.windows.len(),"state":provider.limits.state.as_str()}));
        }
        if verified.len() != contract::catalog().len() {
            return Err("Missing providers in the native harness".into());
        }
        fs::write(
            paths.root.join("verified.json"),
            serde_json::to_vec_pretty(&verified)?,
        )?;
    }
    Ok(())
}

#[test]
fn isolated_flow_ends_with_reopenable_data_for_both_profiles() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        exercise(
            dir.path().join("fresh"),
            profile,
            None,
            |mut state, steps, update| {
                for step in steps {
                    if !matches!(step, Action::OpenSection(_)) {
                        assert!(
                            state.usage.as_ref().is_some_and(|page| page.contains(step))
                                || state
                                    .rows
                                    .iter()
                                    .any(|row| row.action.as_ref() == Some(step))
                                || state.chart.as_ref().is_some_and(|c| c.bars.iter().any(|b| b
                                    .action
                                    .as_ref()
                                    .is_some_and(|s| step == &Action::Command(s.clone())))),
                            "{step:?}"
                        );
                    }
                    state = update(step.clone())?;
                }
                Ok(())
            },
        )
        .unwrap();
    }
}

#[test]
fn quota_counters_reach_usage_and_details_in_both_languages_and_privacy_modes() {
    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = seed(dir.path().join("test"), profile).unwrap();
        let (wake, _) = mpsc::channel();
        let mut app = App::open(paths, wake, Some(Arc::new(Empty)), reading).unwrap();
        let id = "elevenlabs";
        app.prefs.connect(id).unwrap();
        let mut service = Service::new(id, &app.prefs.monitors[id].scope(), profile).unwrap();
        service.provider.plan = Some("private-plan".into());
        let limits = &mut service.provider.limits;
        limits.state = State::Ready;
        limits.updated_at = Some(Timestamp::now());
        limits.windows.push(Window {
            id: "credits".into(),
            name: "private-label".into(),
            group: Some("private-group".into()),
            used_percent: Some(30.),
            used_count: Some(3_021),
            remaining_count: Some(7_013),
            unit: Some("credits".into()),
            display_value: Some("private-description".into()),
            ..Window::default()
        });
        limits.windows.push(Window {
            id: "bonus".into(),
            name: "private-bonus".into(),
            used_percent: Some(100.),
            used_count: Some(1_200),
            remaining_count: Some(0),
            unit: Some("credits".into()),
            // An overage makes used + left an incorrect estimate of the cap.
            display_value: Some("1200 / 1000 credits".into()),
            ..Window::default()
        });
        limits.windows.push(Window {
            id: "uncapped".into(),
            name: "private-uncapped".into(),
            used_count: Some(1),
            unit: Some("credits".into()),
            display_value: Some("1 used · Unlimited".into()),
            ..Window::default()
        });
        app.services.insert(id.into(), service);
        app.selected = Some(id.into());
        for (ko, remaining, head, exact, other) in [
            (
                false,
                true,
                "70% left · 7K credits",
                "7,013 credits left",
                "3,021 credits used",
            ),
            (
                false,
                false,
                "30% used · 3K credits",
                "3,021 credits used",
                "7,013 credits left",
            ),
            (
                true,
                true,
                "70% 남음 · 7K 크레딧",
                "7,013 크레딧 남음",
                "3,021 크레딧 사용",
            ),
            (
                true,
                false,
                "30% 사용 · 3K 크레딧",
                "3,021 크레딧 사용",
                "7,013 크레딧 남음",
            ),
        ] {
            for privacy in [false, true] {
                app.prefs.privacy = privacy;
                app.prefs.ko = ko;
                app.prefs.remaining = remaining;
                app.prefs.compact = true;
                app.section = Section::Usage;
                let usage = app.render();
                assert_eq!(usage.rings[0].detail, head);
                assert!(
                    usage
                        .rows
                        .iter()
                        .any(|r| r.action == Some(Action::SelectProvider(id.into()))
                            && r.detail.starts_with(head))
                );
                app.section = Section::Providers;
                let details = app.render();
                let percent = if remaining { "70%" } else { "30%" };
                let both = format!("{exact} ({percent}) · {other}");
                assert!(details.rows.iter().any(|r| r.detail.contains(&both)));
                let has = |text: &str| details.rows.iter().any(|r| r.detail.contains(text));
                assert!(has(if ko {
                    "0 크레딧 남음"
                } else {
                    "0 credits left"
                }));
                assert_eq!(
                    has(if ko {
                        "한도 1,000 크레딧"
                    } else {
                        "Limit 1,000 credits"
                    }),
                    !privacy
                );
                let uncapped = if ko {
                    "1 크레딧 사용"
                } else {
                    "1 credit used"
                };
                let row = details
                    .rows
                    .iter()
                    .find(|r| r.detail.starts_with(uncapped))
                    .unwrap();
                assert!(!row.detail.contains('%'));
                assert_eq!(
                    row.detail.contains(if ko { "무제한" } else { "Unlimited" }),
                    !privacy
                );
                assert!(
                    details.rings[0]
                        .details
                        .iter()
                        .any(|line| line.contains(&both))
                );
                if privacy {
                    for state in [&usage, &details] {
                        assert!(state.rows.iter().all(
                            |r| !r.title.contains("private-") && !r.detail.contains("private-")
                        ));
                        assert!(!state.rings[0].details.join(" ").contains("private-"));
                    }
                }
                app.prefs.compact = false;
                assert_eq!(
                    app.render().rings[0].detail,
                    head.replace("7K", "7,013").replace("3K", "3,021")
                );
            }
        }
        assert!(app.stop());
    }
}
