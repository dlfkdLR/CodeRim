use super::*;
use coderim_domain::limits::Consumers;
use coderim_ingest::Platform;
use coderim_presentation::focus::Outcome as Focus;
use coderim_presentation::notch::{Session as CardSession, SessionPhase};
use coderim_presentation::{Row, count};
use coderim_runtime::activity::{
    Observer, Phase, Session, Snapshot as ActivitySnapshot, Sources, Tracker,
};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::path::Path;

pub(super) const SCAN_INTERVAL: Duration = Duration::from_secs(2);

pub(super) fn platform(profile: Profile) -> Platform {
    if profile == Profile::Mac {
        Platform::Mac
    } else {
        Platform::Windows
    }
}

fn working(snapshot: &ActivitySnapshot, id: &str) -> bool {
    snapshot.sessions.iter().any(|session| {
        session.provider == id
            && matches!(
                session.phase,
                Phase::Running | Phase::Compacting | Phase::Waiting
            )
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolStatus {
    Idle,
    Busy,
    Unavailable,
    Stale,
}

/// A switch is an explicit, one-shot consumer. Do not populate the display
/// cache, publish sessions, arm alerts or keep a watcher after the review.
pub(super) fn check_switch(
    paths: &Paths,
    source: Source,
    current: &Path,
    target: &Path,
    ticket: &Ticket,
) -> ToolStatus {
    let mut status = ToolStatus::Idle;
    let mut observer = Observer::default();
    for root in std::iter::once(current).chain((current != target).then_some(target)) {
        if !ticket.active() {
            return ToolStatus::Unavailable;
        }
        match fs::symlink_metadata(root) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(m) if m.is_dir() => {}
            _ => {
                status = ToolStatus::Unavailable;
                continue;
            }
        }
        let sessions = root.join("sessions");
        match fs::symlink_metadata(&sessions) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
            Ok(m) if m.is_dir() && fs::read_dir(&sessions).is_ok() => {}
            _ => {
                status = ToolStatus::Unavailable;
                continue;
            }
        }
        // Observer silently omits a source when its record store is missing.
        // An unreadable index must not count as evidence of an idle tool.
        if Store::read_only(&paths.db(source), source)
            .and_then(|store| store.version())
            .is_err()
        {
            status = ToolStatus::Unavailable;
            continue;
        }
        let sources = Sources {
            platform: platform(paths.profile),
            codex: (source == Source::Codex).then(|| root.to_owned()),
            claude: (source == Source::Claude).then(|| root.to_owned()),
            opencode: None,
            records: paths.root.join(coderim_migration::ACTIVE),
        };
        let snapshot =
            observer.scan_while(&sources, Timestamp::now().as_millisecond(), true, || {
                ticket.active()
            });
        if working(&snapshot, source.as_str()) {
            return ToolStatus::Busy;
        }
        if snapshot.sessions.iter().any(|s| s.phase == Phase::Unknown) {
            status = ToolStatus::Unavailable;
        }
    }
    status
}

#[derive(Clone)]
pub(super) struct Target {
    pub item: Session,
    scope: u64,
    expand: Option<u64>,
}

#[derive(Default)]
pub(super) struct Activity {
    watch: Option<Watches>,
    watched: Vec<PathBuf>,
    pub targets: std::collections::VecDeque<(u64, Target)>,
    retry: Option<(Target, Focus)>,
    pub observer: Arc<std::sync::Mutex<Observer>>,
    pub job: Job,
    pub next: Option<Instant>,
    pub tracker: Tracker,
    pub current: ActivitySnapshot,
    pub expand: Option<u64>,
    pub revision: u64,
    pub show_chats: bool,
    pub force_discovery: bool,
    pub page: usize,
    local_target: Option<Session>,
}

/// Group visible children beneath their parent without turning a context
/// heading into an extra live task, token count, sound or mobile update.
struct Tree<'a> {
    nodes: Vec<(&'a str, &'a str)>,
    parents: Vec<Option<usize>>,
    ordered: Vec<(usize, usize)>,
}

fn hierarchy<'a>(sessions: &[&'a Session]) -> Tree<'a> {
    let mut nodes = sessions
        .iter()
        .map(|s| (s.provider, s.key.as_str()))
        .collect::<Vec<_>>();
    let mut ids = nodes
        .iter()
        .copied()
        .enumerate()
        .map(|(i, k)| (k, i))
        .collect::<BTreeMap<_, _>>();
    let mut parents = Vec::with_capacity(sessions.len());
    for session in sessions {
        parents.push(
            session
                .parent
                .as_deref()
                .filter(|p| !p.is_empty() && *p != session.key)
                .map(|key| {
                    let relation = (session.provider, key);
                    *ids.entry(relation).or_insert_with(|| {
                        nodes.push(relation);
                        nodes.len() - 1
                    })
                }),
        );
    }
    parents.resize(nodes.len(), None);
    // Visit each link once. Break one edge per cycle, then process children
    // before their parents without recursing on untrusted metadata.
    let mut visited = vec![false; nodes.len()];
    let mut complete = vec![false; nodes.len()];
    let mut order = Vec::with_capacity(nodes.len());
    let mut path = Vec::new();
    for start in 0..nodes.len() {
        let mut node = start;
        while !visited[node] {
            visited[node] = true;
            path.push(node);
            let Some(parent) = parents[node] else { break };
            if visited[parent] && !complete[parent] {
                parents[node] = None;
                break;
            }
            node = parent;
        }
        while let Some(node) = path.pop() {
            complete[node] = true;
            order.push(node);
        }
    }
    // Preserve waiting > working > idle at every level of the tree. Within
    // each rank the earliest input index has the most recent activity.
    let mut priority = vec![(4, usize::MAX); nodes.len()];
    for (i, s) in sessions.iter().enumerate() {
        let rank = match s.phase {
            Phase::Waiting => 0,
            Phase::Running | Phase::Compacting => 1,
            Phase::Done => 2,
            Phase::Stopped | Phase::Unknown => 3,
        };
        priority[i] = (rank, i);
    }
    let mut roots = Vec::new();
    let mut children = vec![Vec::new(); nodes.len()];
    for index in order.into_iter().rev() {
        if let Some(parent) = parents[index] {
            priority[parent].0 = priority[parent].0.min(priority[index].0);
            priority[parent].1 = priority[parent].1.min(priority[index].1);
            children[parent].push(index);
        } else {
            roots.push(index);
        }
    }
    roots.sort_unstable_by_key(|&i| priority[i]);
    for family in &mut children {
        family.sort_unstable_by_key(|&i| priority[i]);
    }
    let mut ordered = Vec::with_capacity(nodes.len());
    let mut stack = roots.into_iter().rev().map(|i| (i, 0)).collect::<Vec<_>>();
    while let Some((index, depth)) = stack.pop() {
        ordered.push((index, depth));
        stack.extend(children[index].iter().rev().map(|&i| (i, depth + 1)));
    }
    Tree {
        nodes,
        parents,
        ordered,
    }
}

impl App {
    pub(super) fn ring_activity(&self, id: &str) -> coderim_presentation::RingActivity {
        use coderim_presentation::RingActivity;
        self.activity
            .current
            .sessions
            .iter()
            .filter(|s| s.provider == id)
            .map(|s| match s.phase {
                Phase::Waiting => RingActivity::Waiting,
                Phase::Running | Phase::Compacting => RingActivity::Working,
                Phase::Unknown | Phase::Done | Phase::Stopped => RingActivity::Idle,
            })
            .max()
            .unwrap_or_default()
    }

    pub(super) fn active_tool(&self, id: &str) -> bool {
        working(&self.activity.current, id)
    }

    fn consumers(&self) -> Consumers {
        Consumers {
            visible: self.prefs.visible,
            thresholds: self.prefs.thresholds,
            completion: self.prefs.completion
                && (self.paths.profile == Profile::Windows
                    || self.prefs.completion_banners
                    || self.prefs.play_sound
                    || (self.prefs.peek_on_completion && self.prefs.visible)),
            mobile: self.mobile.client.is_connected(),
            activity_view: self.section == Section::Usage
                && self.chat_index_enabled()
                && (self.activity.show_chats
                    || self.paths.profile == Profile::Mac
                        && self.selection.range == analytics::Range::All
                    || !self.search.is_empty()
                    || self.selection.dimension == coderim_storage::Dimension::Session),
        }
    }
    pub(super) fn retire_jumps(&mut self) {
        self.activity.revision = self.activity.revision.wrapping_add(1);
        self.activity.targets.clear();
        self.activity.retry = None;
        if let Some(target) = self.activity.local_target.take()
            && self.source.as_str() == target.provider
            && self.selection.session.as_deref() == Some(target.key.as_str())
        {
            self.usage.reset();
            self.selection = Selection::default();
            self.search.clear();
            self.invalidate_query();
        }
        self.activity.expand = None;
        if matches!(self.effect, Some((_, Response::Session(_)))) {
            self.effect = None;
        }
        if self.notice.as_ref().is_some_and(|note| note.task) {
            self.notice = None;
        }
    }
    pub(super) fn reset_activity(&mut self) {
        self.retire_jumps();
        self.activity = Activity {
            revision: self.activity.revision,
            ..Activity::default()
        };
        self.notice = None;
        self.schedule_activity(true);
    }
    pub(super) fn schedule_activity(&mut self, discover: bool) {
        if !self.consumers().expand_on_completion() || !self.prefs.peek_on_completion {
            self.activity.expand = None;
        }
        let enabled = |id: &str| {
            self.services.contains_key(id)
                && self.prefs.collects(id)
                && self.prefs.monitors.get(id).is_some_and(|m| !m.paused)
        };
        let subscribed = self.stats.keys().any(|id| enabled(id))
            || self.paths.profile == Profile::Mac && enabled("opencode");
        if !subscribed || !self.consumers().watch_activity() {
            self.activity.watch = None;
            self.activity.watched.clear();
            self.activity.job.cancel();
            if self.activity.next.is_some() {
                self.activity.observer = Arc::default();
            }
            self.activity.current = ActivitySnapshot::default();
            self.activity.tracker = Tracker::default();
            self.activity.next = None;
            return;
        }
        if self.paths.profile == Profile::Mac {
            let mut roots = Vec::new();
            // Automatic collection already has a coalescing JSONL watcher.
            // Other cadences still allow demand-driven local task monitoring.
            if self.prefs.cadence != Cadence::Automatic {
                for source in [Source::Codex, Source::Claude] {
                    if enabled(source.as_str())
                        && self.prefs.collects(source.as_str())
                        && let Some(paths) = self.observed_paths(source)
                    {
                        roots.extend(paths.folders(source));
                    }
                }
            }
            if enabled("claude")
                && let Some(paths) = self.observed_paths(Source::Claude)
            {
                roots.push(paths.claude.join("sessions"));
            }
            if enabled("opencode") {
                roots.push(self.paths.home.join(".local/share/opencode"));
            }
            if self.activity.watched != roots {
                self.activity.watch = if roots.is_empty() {
                    None
                } else {
                    let post = self.post.clone();
                    Watches::activity(&roots, move || post.send(Completed::ActivityFile)).ok()
                };
                self.activity.watched = roots;
            }
        }
        self.activity.force_discovery |= discover;
        if discover || self.activity.next.is_none() {
            self.activity.next = Some(Instant::now());
        }
    }
    pub(super) fn activity_file_changed(&mut self) {
        if self.paths.profile == Profile::Mac
            && let Some(next) = &mut self.activity.next
        {
            *next = (*next).min(Instant::now() + Duration::from_millis(200));
            self.activity.force_discovery = true;
        }
    }
    pub(super) fn scan_activity(&mut self) {
        if self.activity.next.is_none_or(|at| at > Instant::now()) {
            return;
        }
        let interval = if self.paths.profile == Profile::Mac {
            SCAN_INTERVAL
        } else {
            Duration::from_secs(3)
        };
        self.activity.next = Some(Instant::now() + interval);
        if self.activity.job.busy() {
            return;
        }
        if let Some(watch) = &self.activity.watch {
            watch.take();
        }
        let active = |id: &str| {
            self.prefs.collects(id) && self.prefs.monitors.get(id).is_some_and(|m| !m.paused)
        };
        let sources = Sources {
            platform: platform(self.paths.profile),
            codex: (self.stats.contains_key("codex") && active("codex"))
                .then(|| self.observed_paths(Source::Codex).map(|p| p.codex))
                .flatten(),
            claude: (self.stats.contains_key("claude") && active("claude"))
                .then(|| self.observed_paths(Source::Claude).map(|p| p.claude))
                .flatten(),
            opencode: (self.services.contains_key("opencode") && active("opencode"))
                .then(|| self.paths.home.join(".local/share/opencode/opencode.db")),
            records: self.paths.root.join(coderim_migration::ACTIVE),
        };
        let post = self.post.clone();
        let ticket = self.activity.job.begin();
        let observer = self.activity.observer.clone();
        let discover = std::mem::take(&mut self.activity.force_discovery);
        let hide_names = !self.prefs.show_sessions;
        if !self.reader.submit(move || {
            if !ticket.active() {
                return;
            }
            let mut observer = observer.lock().expect("activity observer");
            observer.hide_names(hide_names);
            let snapshot = observer.scan_while(
                &sources,
                Timestamp::now().as_millisecond(),
                discover,
                || ticket.active(),
            );
            if ticket.active() {
                post.send(Completed::Activity(ticket, snapshot));
            }
        }) {
            self.activity.job.cancel();
            self.activity.force_discovery = true;
        }
    }
    pub(super) fn apply_activity(&mut self, ticket: Ticket, value: ActivitySnapshot) {
        if !self.activity.job.complete(&ticket) {
            return;
        }
        let changed = self.activity.current.sessions.iter().any(|old| {
            old.provider == "claude"
                && old.parent.is_none()
                && value
                    .sessions
                    .iter()
                    .find(|s| s.provider == old.provider && s.key == old.key)
                    .is_none_or(|s| s.owner != old.owner || s.id != old.id)
        });
        if changed {
            self.retire_jumps();
            self.mobile.invalidate();
        }
        let mut events = self.activity.tracker.update(&value.sessions);
        events.sort_by_key(|event| std::cmp::Reverse(event.since_ms));
        self.activity.current = value;
        if !self.consumers().completion {
            return;
        }
        if let Some(item) = events
            .iter()
            .find(|s| self.prefs.child_sound || s.parent.is_none())
            .or_else(|| events.first())
        {
            let title = contract::provider(item.provider).map_or("CodeRim", |s| s.name.as_str());
            let label = self.phase(item.phase);
            let mut body = if !self.prefs.show_sessions || item.title.is_empty() {
                label.to_owned()
            } else {
                format!("{} · {label}", item.title)
            };
            if events.len() > 1 {
                let more = events.len() - 1;
                if self.prefs.ko {
                    body.push_str(&format!(" · 외 {more}건"));
                } else {
                    body.push_str(&format!(" · +{more} more"));
                }
            }
            self.serial += 1;
            let waiting = item.phase == Phase::Waiting;
            let activity = if !self.prefs.show_sessions {
                None
            } else {
                if self.activity.targets.len() >= 32 {
                    self.activity.targets.pop_front();
                }
                let target = self.bind_activity(item.clone());
                self.activity.targets.push_back((self.serial, target));
                Some(self.serial)
            };
            self.notice = Some(Notification {
                task: true,
                activity,
                serial: self.serial,
                title: title.into(),
                body,
                banner: self.paths.profile == Profile::Windows || self.prefs.completion_banners,
                sound: if !self.prefs.play_sound
                    || (item.parent.is_some() && !self.prefs.child_sound)
                {
                    NotificationSound::Silent
                } else if waiting {
                    NotificationSound::NeedsInput(self.prefs.waiting_chime.clone())
                } else {
                    NotificationSound::Finished(self.prefs.finished_chime.clone())
                },
            });
            if activity.is_some()
                && (self.paths.profile != Profile::Mac || self.prefs.shows_in_notch(item.provider))
                && self.prefs.peek_on_completion
                && self.consumers().expand_on_completion()
            {
                self.activity.expand = Some(self.serial);
            }
        }
    }
    fn phase(&self, phase: Phase) -> &'static str {
        match phase {
            Phase::Running => self.text("작업 중", "Working"),
            Phase::Waiting => self.text("입력 대기", "Needs input"),
            Phase::Compacting => self.text("컨텍스트 압축 중", "Compacting"),
            Phase::Done => self.text("작업 완료", "Completed"),
            Phase::Stopped => self.text("중단됨", "Stopped"),
            Phase::Unknown => self.text("상태 미상", "Unknown"),
        }
    }
    pub(super) fn activity_rows(&self, now: Timestamp) -> Vec<Row> {
        self.session_rows(now, None)
            .into_iter()
            .map(|session| Row {
                title: session.title,
                detail: session.detail,
                action: session.action,
            })
            .collect()
    }

    pub(super) fn session_rows(&self, now: Timestamp, provider: Option<&str>) -> Vec<CardSession> {
        let sessions = self
            .activity
            .current
            .sessions
            .iter()
            .filter(|s| {
                provider.is_none_or(|id| id == s.provider)
                    && (self.prefs.show_unknown || s.phase != Phase::Unknown)
                    && (self.prefs.show_agents || s.parent.is_none())
            })
            .collect::<Vec<_>>();
        let tree = hierarchy(&sessions);
        let names = tree
            .nodes
            .iter()
            .enumerate()
            .map(|(i, &(provider, key))| {
                if self.prefs.show_sessions {
                    if let Some(s) = sessions.get(i) {
                        if !s.title.is_empty() {
                            return s.title.clone();
                        }
                    } else if provider == "codex"
                        && let Some(entry) = self
                            .activity
                            .current
                            .catalog
                            .iter()
                            .find(|entry| entry.key == key && !entry.title.is_empty())
                    {
                        return entry.title.clone();
                    }
                }
                format!("{provider} {}", i + 1)
            })
            .collect::<Vec<_>>();
        tree.ordered
            .iter()
            .map(|&(i, depth)| {
                let id = if !self.prefs.show_sessions {
                    format!("session-{i}")
                } else {
                    tree.nodes[i].1.to_owned()
                };
                let Some(s) = sessions.get(i) else {
                    return CardSession {
                        id,
                        depth,
                        title: names[i].clone(),
                        detail: self
                            .text(
                                "상위 대화 · 현재 활동 목록에 없음",
                                "Parent conversation · not in live activity",
                            )
                            .into(),
                        action: None,
                        ..Default::default()
                    };
                };
                let title = if depth == 0 || provider.is_some() {
                    names[i].clone()
                } else {
                    format!(
                        "{}↳ {}",
                        "  ".repeat(depth.saturating_sub(1).min(4)),
                        names[i]
                    )
                };
                let mut text = vec![self.phase(s.phase).into()];
                if provider.is_none()
                    && let Some(parent) = tree.parents[i]
                {
                    text.push(format!("{} {}", self.text("상위", "Parent"), names[parent]));
                }
                if self.prefs.show_activity_tokens
                    && let Some(n) = s.tokens
                {
                    text.push(format!(
                        "{} {}",
                        count(n, true),
                        self.text("토큰", "tokens")
                    ));
                }
                if self.prefs.show_duration && matches!(s.phase, Phase::Running | Phase::Compacting)
                {
                    text.push(format!(
                        "{}s",
                        (now.as_millisecond() - s.since_ms).max(0) / 1000
                    ));
                }
                if self.prefs.show_agents && s.children > 0 {
                    text.push(format!("+{} {}", s.children, self.text("하위", "agents")));
                }
                if let Some(e) = &s.effort {
                    text.push(e.clone());
                }
                if s.fast == Some(true) {
                    text.push(self.text("빠른 모드", "Fast").into());
                }
                CardSession {
                    id,
                    depth,
                    remote: false,
                    phase: match s.phase {
                        Phase::Waiting => SessionPhase::Waiting,
                        Phase::Running | Phase::Compacting => SessionPhase::Working,
                        Phase::Done | Phase::Stopped => SessionPhase::Idle,
                        Phase::Unknown => SessionPhase::Unknown,
                    },
                    title,
                    detail: text.join(" · "),
                    action: (self.prefs.show_sessions
                        && !(s.provider == "claude" && s.parent.is_some() && s.owner.is_none()))
                    .then(|| Action::Command(self.activity_command(s))),
                }
            })
            .collect()
    }

    fn chat_enabled(&self, id: &str) -> bool {
        self.prefs.show_detail
            && self.prefs.collects(id)
            && self.prefs.show_sessions
            && self.services.contains_key(id)
            && self.prefs.monitors.get(id).is_some_and(|m| !m.paused)
            && !self.clearing.contains(id)
    }

    pub(super) fn chat_index_enabled(&self) -> bool {
        self.source == Source::Codex && self.chat_enabled("codex")
    }

    pub(super) fn chat_rows(&self) -> Vec<Row> {
        let mut rows = Vec::new();
        if !self.chat_enabled(self.source.as_str()) {
            return rows;
        }
        if let Some(s) = &self.activity.local_target
            && self.selection.session.as_deref() == Some(&s.key)
            && self.source.as_str() == s.provider
        {
            rows.push(Row {
                title: self.text("이 기기의 세션", "Session on this device").into(),
                detail: if s.title.is_empty() {
                    s.provider.to_owned()
                } else {
                    s.title.clone()
                },
                action: Some(Action::Command("reset-filter".into())),
            });
        }
        if self.source != Source::Codex {
            return rows;
        }
        rows.extend(self.activity_rows(Timestamp::now()));
        rows.push(Row {
            title: self.text("대화 색인", "Chat index").into(),
            detail: if self.activity.show_chats {
                self.text("접기", "Collapse")
            } else if self.prefs.show_projects {
                self.text(
                    "제목·프로젝트·날짜·ID 검색",
                    "Search title, project, date or ID",
                )
            } else {
                self.text("제목·날짜·ID 검색", "Search title, date or ID")
            }
            .into(),
            action: Some(Action::Command("chats".into())),
        });
        if !self.activity.show_chats && self.search.is_empty() {
            return rows;
        }
        let start = self.activity.page.saturating_mul(50);
        let matches = coderim_runtime::activity::matching_visible_chats(
            &self.activity.current.catalog,
            if self.paths.profile == Profile::Mac {
                coderim_storage::DisplaySearch::localized(&self.search)
            } else {
                coderim_storage::DisplaySearch::new(&self.search)
            },
            &self.zone,
            self.prefs.show_projects,
            self.prefs.show_time,
        )
        .skip(start)
        .take(51)
        .collect::<Vec<_>>();
        if start > 0 {
            rows.push(Row {
                title: self.text("이전 대화", "Previous chats").into(),
                detail: String::new(),
                action: Some(Action::Command("chats-prev".into())),
            });
        }
        for &(i, item) in matches.iter().take(50) {
            let title = if item.title.is_empty() {
                format!("Codex {}", i + 1)
            } else {
                item.title.clone()
            };
            let mut text = vec![item.source.clone()];
            if self.prefs.show_projects && !item.project.is_empty() && item.project != item.title {
                text.push(item.project.clone());
            }
            if item.at > 0 {
                text.push(self.time(Timestamp::from_millisecond(item.at).ok()));
            }
            if item.archived {
                text.push(self.text("보관", "Archived").into());
            }
            if item.index_only {
                text.push(
                    self.text("색인 전용 · 합계 제외", "Index only · excluded from totals")
                        .into(),
                );
                if let Some(n) = item.tokens {
                    text.push(count(n, true));
                }
            }
            if let Some(effort) = &item.effort {
                text.push(effort.clone());
            }
            if item.fast == Some(true) {
                text.push(self.text("빠른 모드", "Fast").into());
            }
            rows.push(Row {
                title,
                detail: text.join(" · "),
                action: Some(Action::Command(format!("chat/{}", item.key))),
            });
        }
        if matches.len() > 50 {
            rows.push(Row {
                title: self.text("다음 대화", "Next chats").into(),
                detail: String::new(),
                action: Some(Action::Command("chats-next".into())),
            });
        }
        rows
    }
    fn activity_scope(&self, item: &Session) -> u64 {
        let mut hash = DefaultHasher::new();
        self.activity.revision.hash(&mut hash);
        item.provider.hash(&mut hash);
        item.key.hash(&mut hash);
        item.id.hash(&mut hash);
        item.owner
            .map(|owner| (owner.pid, owner.parent, owner.started))
            .hash(&mut hash);
        if let Some(monitor) = self.prefs.monitors.get(item.provider) {
            monitor.scope().hash(&mut hash);
        }
        if let Some(service) = self.services.get(item.provider) {
            service.scope().hash(&mut hash);
            std::mem::discriminant(service.measured_account()).hash(&mut hash);
            if let providers::MeasuredAccount::Verified(account) = service.measured_account() {
                account.hash(&mut hash);
            }
        }
        hash.finish()
    }
    fn bind_activity(&self, item: Session) -> Target {
        Target {
            scope: self.activity_scope(&item),
            item,
            expand: self.activity.expand,
        }
    }
    pub(super) fn activity_command(&self, item: &Session) -> String {
        format!(
            "activity/{}/{}/{}",
            item.provider,
            item.key,
            self.activity_scope(item)
        )
    }
    fn valid_jump(&self, target: &Target) -> bool {
        let item = &target.item;
        self.prefs.show_sessions
            && self.services.contains_key(item.provider)
            && self
                .prefs
                .monitors
                .get(item.provider)
                .is_some_and(|m| !m.paused)
            && self.prefs.collects(item.provider)
            && !self.clear_pending(item.provider)
            && target.scope == self.activity_scope(item)
    }
    fn owner_present(&self, item: &Session) -> bool {
        self.activity.current.sessions.iter().any(|s| {
            s.provider == item.provider
                && s.key == item.key
                && s.id == item.id
                && s.owner == item.owner
        })
    }
    pub(super) fn activity_action(&mut self, cmd: &str, arg: &str) {
        let item = match cmd {
            "activity" => self
                .activity
                .current
                .sessions
                .iter()
                .find(|s| {
                    self.activity_command(s).strip_prefix("activity/") == Some(arg)
                        && !(s.provider == "claude" && s.parent.is_some() && s.owner.is_none())
                })
                .cloned(),
            "chat" if self.chat_index_enabled() => self
                .activity
                .current
                .catalog
                .iter()
                .find(|entry| entry.key == arg)
                .map(|s| Session {
                    provider: "codex",
                    id: s.id.clone(),
                    key: s.key.clone(),
                    title: s.title.clone(),
                    ..Session::default()
                }),
            _ => None,
        };
        if let Some(item) = item {
            self.open_activity(self.bind_activity(item));
        }
    }
    pub(super) fn has_focus_target(&self, serial: u64) -> bool {
        self.prefs.completion
            && self
                .activity
                .targets
                .iter()
                .any(|(id, target)| *id == serial && self.valid_jump(target))
    }
    pub(super) fn focus_session(&mut self, serial: u64) {
        if self.has_focus_target(serial)
            && let Some((_, target)) = self
                .activity
                .targets
                .iter()
                .find(|(id, _)| *id == serial)
                .cloned()
        {
            self.open_activity(Target {
                expand: Some(serial),
                ..target
            });
        }
    }
    fn open_activity(&mut self, target: Target) {
        if !self.valid_jump(&target) {
            return;
        }
        let item = &target.item;
        if let Some(url) = item.target() {
            self.request(Effect::Open(url), Response::Session(Box::new(target)));
        } else if item.provider == "claude"
            && let Some(owner) = item.owner
        {
            if self.owner_present(item) {
                self.request(
                    Effect::FocusOwner(owner),
                    Response::Session(Box::new(target)),
                );
            } else {
                self.activity.local_target = None;
                self.activity.retry = None;
                self.usage.reset();
                self.selection = Selection::default();
                self.search.clear();
                self.invalidate_query();
                self.section = Section::Usage;
                self.message(
                    "작업 소유자가 변경되어 사용량을 열었습니다.",
                    "The task owner changed. Opened Usage.",
                );
                self.request(Effect::ShowSettings, Response::Native);
            }
        } else {
            self.open_local_session(item);
        }
    }
    pub(super) fn focus_response(&mut self, target: Target, reply: Reply) {
        if !self.valid_jump(&target)
            || target.item.owner.is_some() && !self.owner_present(&target.item)
        {
            return;
        }
        let result = match reply {
            Reply::Focus(result) => result,
            Reply::Success if target.item.target().is_some() => {
                self.message(
                    "macOS가 Codex 대화 열기 요청을 받았습니다.",
                    "macOS accepted the request to open the Codex thread.",
                );
                Focus::Selected
            }
            Reply::Success => Focus::AppOnly,
            Reply::Failed => Focus::Failed,
            _ => return,
        };
        if result == Focus::Selected {
            if target.expand == self.activity.expand {
                self.activity.expand = None;
            }
            self.activity.retry = None;
            if target.item.target().is_none() {
                self.message("작업 탭으로 이동했습니다.", "Switched to the task tab.");
            }
            return;
        }
        if result != Focus::AppOnly {
            self.open_local_session(&target.item);
        }
        self.activity.retry = Some((target, result));
        self.banner = self.focus_reason(result).to_owned();
    }
    fn focus_reason(&self, result: Focus) -> &'static str {
        match result {
            Focus::AppOnly => self.text(
                "앱만 열렸습니다. 작업 탭은 확인하지 못했습니다.",
                "Opened the app. Could not verify the task tab.",
            ),
            Focus::Denied => self.text(
                "터미널 제어 권한이 없습니다. 시스템 설정에서 자동화 권한을 확인하세요.",
                "Terminal control was denied. Review Automation in System Settings.",
            ),
            Focus::Ambiguous => self.text(
                "일치하는 탭이 여러 개여서 선택하지 않았습니다.",
                "Multiple tabs match. No tab was selected.",
            ),
            Focus::Closed => self.text(
                "작업 탭이나 앱이 닫혔습니다.",
                "The task tab or application closed.",
            ),
            _ => self.text(
                "작업을 열지 못했습니다. 사용량에서 다시 시도하세요.",
                "Could not open the task. Retry from Usage.",
            ),
        }
    }
    pub(super) fn retry_focus(&mut self, usage: bool) {
        if let Some((target, _)) = self.activity.retry.clone()
            && self.valid_jump(&target)
        {
            if usage {
                self.open_local_session(&target.item);
            } else {
                self.open_activity(target);
            }
        }
    }
    pub(super) fn focus_rows(&self, rows: &mut view::Rows) {
        if let Some((target, reason)) = &self.activity.retry
            && self.valid_jump(target)
        {
            rows.cmd(
                "작업으로 돌아가기",
                "Return to task",
                self.focus_reason(*reason),
                "focus-retry",
            );
            rows.cmd("사용량 보기", "View usage", "", "focus-usage");
        }
    }
    pub(super) fn focus_section(&self, page: &mut coderim_presentation::usage::UsagePage) {
        use coderim_presentation::usage::{Choice, Item, Section};
        if let Some((target, reason)) = &self.activity.retry
            && self.valid_jump(target)
        {
            page.sections.insert(
                0,
                Section {
                    title: self.text("작업으로 돌아가기", "Return to task").into(),
                    subtitle: self.focus_reason(*reason).into(),
                    content: vec![Item::Links(vec![
                        Choice::command(self.text("다시 시도", "Retry"), "focus-retry", false),
                        Choice::command(
                            self.text("사용량 보기", "View usage"),
                            "focus-usage",
                            false,
                        ),
                    ])],
                    card: true,
                    ..Default::default()
                },
            );
        }
    }
    pub(super) fn open_local_session(&mut self, item: &Session) {
        if !self.services.contains_key(item.provider) {
            return;
        }
        self.begin_usage_route();
        let source = local_source(item.provider);
        if let Some(source) = source {
            self.source = source;
        }
        // A delayed focus reply may arrive after the user has disabled
        // session analytics. Never restore the filter in that case.
        let mac = self.paths.profile == Profile::Mac;
        let select = source.is_some()
            && self.chat_enabled(item.provider)
            && (!mac
                || (!self.clear_pending(item.provider)
                    && !matches!(item.key.as_str(), "" | "unknown")
                    && (self.prefs.show_agents || item.parent.is_none())));
        self.activity.local_target = select.then(|| item.clone());
        if select {
            let selection = Selection {
                session: Some(item.key.clone()),
                range: analytics::Range::All,
                ..Selection::default()
            };
            if mac {
                // The Mac overview always shows device totals. Use the same
                // session detail and Back path as a selection in the list.
                self.push_usage(usage::Detail::Session, selection);
            } else {
                self.selection = selection;
                self.analyze();
            }
        } else {
            self.analyze();
        }
        self.request(Effect::ShowSettings, Response::Native);
    }
}

#[test]
fn chat_rows_page_after_search_and_hide_cached_entries_when_protected() {
    use coderim_runtime::activity::IndexItem;

    for profile in [Profile::Mac, Profile::Windows] {
        let dir = tempfile::tempdir().unwrap();
        let paths = tests::paths(&dir, profile);
        fs::create_dir_all(&paths.root).unwrap();
        let (mut prefs, _) = Settings::load(&paths.root).unwrap();
        prefs.connect("codex").unwrap();
        prefs.connect("claude").unwrap();
        prefs.ko = profile == Profile::Mac;
        prefs.save(&paths.root).unwrap();
        let mut app = App::open(
            paths,
            mpsc::channel().0,
            Some(Arc::new(tests::Memory::default())),
            |_| panic!("a chat index needs no provider request"),
        )
        .unwrap();
        app.activity.current.catalog = Arc::new(
            (0..51)
                .map(|i| IndexItem {
                    id: format!("00000000-0000-4000-8000-{i:012}"),
                    key: format!("key-{i}"),
                    title: format!("Chat {i}"),
                    project: if i == 50 {
                        "Synthetic Project".into()
                    } else {
                        String::new()
                    },
                    index_only: true,
                    tokens: Some(222),
                    ..IndexItem::default()
                })
                .collect(),
        );
        app.activity.show_chats = true;
        assert!(app.consumers().activity_view);
        let first = app.chat_rows();
        assert_eq!(first.len(), 52);
        assert_eq!(
            first.last().unwrap().action,
            Some(Action::Command("chats-next".into()))
        );
        app.activity.page = 1;
        let next = app.chat_rows();
        assert_eq!(next.len(), 3);
        assert_eq!(next[2].title, "Chat 50");
        app.activity.page = 0;
        app.search = "synthetic project".into();
        let matched = app.chat_rows();
        assert_eq!(matched.len(), 2);
        assert!(matched[1].detail.contains("Synthetic Project"));
        assert_eq!(
            matched[1].action,
            Some(Action::Command("chat/key-50".into()))
        );
        app.prefs.show_projects = false;
        assert_eq!(app.chat_rows().len(), 1);
        app.search = "Chat 50".into();
        let by_title = app.chat_rows();
        assert_eq!(by_title.len(), 2);
        assert!(!by_title[1].detail.contains("Synthetic Project"));
        app.activity_action("chat", "key-50");
        assert!(app.effect.take().is_some());
        let hidden = |app: &mut App| {
            assert!(!app.consumers().activity_view);
            assert!(app.chat_rows().is_empty());
            app.activity_action("chat", "key-50");
            assert!(app.effect.is_none());
        };
        let target = Session {
            provider: "claude",
            title: "Claude task".into(),
            key: "claude-key".into(),
            ..Session::default()
        };
        for (details, sessions) in [(false, true), (true, false)] {
            app.prefs.show_detail = details;
            app.prefs.show_sessions = sessions;
            hidden(&mut app);
            app.open_local_session(&target);
            assert!(app.selection.session.is_none());
            assert!(app.activity.local_target.is_none());
            if profile == Profile::Mac {
                let page = app.render().usage.unwrap();
                assert!(page.detail.is_none() && !page.can_go_back && page.tabs[0].selected);
            }
            app.effect = None;
            app.source = Source::Codex;
        }
        app.prefs.show_detail = true;
        app.prefs.show_sessions = true;
        app.source = Source::Claude;
        hidden(&mut app);
        if profile == Profile::Mac {
            app.prefs.show_agents = false;
            for (key, parent) in [("child", Some("parent")), ("unknown", None), ("", None)] {
                let protected = Session {
                    parent: parent.map(str::to_owned),
                    key: key.into(),
                    ..target.clone()
                };
                app.open_local_session(&protected);
                assert!(app.activity.local_target.is_none() && app.selection.session.is_none());
                assert!(app.render().usage.unwrap().detail.is_none());
                app.effect = None;
            }
            app.incomplete_clear.insert("claude".into());
            app.open_local_session(&target);
            assert!(app.selection.session.is_none() && app.activity.local_target.is_none());
            app.incomplete_clear.remove("claude");
            app.effect = None;
        }
        app.open_local_session(&target);
        assert_eq!(app.chat_rows().len(), 1);
        assert_eq!(app.chat_rows()[0].detail, "Claude task");
        app.effect = None;
        app.source = Source::Codex;
        app.prefs.monitor("codex").unwrap().paused = true;
        hidden(&mut app);
        app.prefs.monitor("codex").unwrap().paused = false;
        app.clearing.insert("codex".into());
        hidden(&mut app);
    }
}
