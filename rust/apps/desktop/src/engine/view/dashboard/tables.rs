//! Rankings and inline disclosure use report-local indices for actions. Only
//! expanded rows request human-readable session references in the projection.
use super::*;

const PER_PAGE: usize = 50;

fn start(page: usize, len: usize) -> usize {
    page.min(len.saturating_sub(1) / PER_PAGE) * PER_PAGE
}

impl App {
    fn pagination(&self, panel: &mut Block, key: &str, offset: usize, length: usize) {
        if length <= PER_PAGE {
            return;
        }
        let mut links = vec![];
        if offset > 0 {
            links.push(link(
                self.text("이전", "Previous"),
                cmd(format!("usage/page/{key}/prev")),
                "chevron.left",
            ));
        }
        if offset + PER_PAGE < length {
            links.push(link(
                self.text("다음", "Next"),
                cmd(format!("usage/page/{key}/next")),
                "chevron.right",
            ));
        }
        panel.content.push(Item::Text(format!(
            "{}–{} / {}",
            offset + 1,
            (offset + PER_PAGE).min(length),
            length
        )));
        panel.content.push(Item::Links(links));
    }

    pub(super) fn group_name(&self, group: &Group, dim: Dimension) -> String {
        if group.key == "unknown" {
            return match dim {
                Dimension::Session => self.text("미지정 세션", "Unknown session"),
                Dimension::Project => self.text("미지정 프로젝트", "Unknown project"),
                _ => self.text("미지정 모델", "Unknown model"),
            }
            .into();
        }
        if dim == Dimension::Session {
            return crate::engine::usage::Labels::new(&self.prefs)
                .session(group, &self.zone)
                .into_owned();
        }
        group.label.clone()
    }

    fn session_caption(&self, report: &Report, key: &str) -> String {
        self.activity
            .current
            .catalog
            .iter()
            .find(|s| {
                self.source == Source::Codex && s.key == key && !s.index_only && !s.title.is_empty()
            })
            .map(|s| s.title.clone())
            .or_else(|| {
                self.activity
                    .current
                    .sessions
                    .iter()
                    .find(|s| {
                        s.provider == self.source.as_str() && s.key == key && !s.title.is_empty()
                    })
                    .map(|s| s.title.clone())
            })
            .or_else(|| {
                report
                    .groups(Dimension::Session)
                    .iter()
                    .find(|g| g.key == key)
                    .map(|g| self.group_name(g, Dimension::Session))
            })
            .unwrap_or_else(|| self.text("제목 없는 세션", "Untitled session").into())
    }

    fn lead_model(&self, group: &Group) -> String {
        let Some((model, _)) = group
            .models
            .iter()
            .max_by(|a, b| a.1.cmp(b.1).then(b.0.cmp(a.0)))
        else {
            return String::new();
        };
        if group.models.len() > 1 {
            format!("{model} +{}", group.models.len() - 1)
        } else {
            model.clone()
        }
    }

    fn rank(
        &self,
        report: &Report,
        group: &Group,
        dimension: Dimension,
        i: usize,
        change: Option<&analytics::Comparison>,
    ) -> Rank {
        let key = match dimension {
            Dimension::Model => "model",
            Dimension::Project => "project",
            _ => "session",
        };
        let mut pieces = Vec::new();
        if dimension != Dimension::Model {
            let lead = self.lead_model(group);
            if !lead.is_empty() {
                pieces.push(lead);
            }
        }
        if dimension == Dimension::Session {
            if self.prefs.show_time {
                let stamp = Timestamp::from_millisecond(group.latest_ms).ok();
                // The fallback session title already includes the local date.
                let dated =
                    group.key != "unknown" && (group.label == group.key || group.label.is_empty());
                pieces.push(if dated && let Some(t) = stamp {
                    t.to_zoned(self.zone.clone()).strftime("%H:%M").to_string()
                } else {
                    self.time(stamp)
                });
            }
        } else if self.prefs.show_sessions {
            pieces.push(format!(
                "{} {}",
                group.sessions,
                self.text(
                    "세션",
                    if group.sessions == 1 {
                        "session"
                    } else {
                        "sessions"
                    }
                )
            ));
        }
        if matches!(dimension, Dimension::Project | Dimension::Model)
            && self.source == Source::Codex
            && self.prefs.show_cost
        {
            pieces.push(format!(
                "{} {}",
                self.text("API 추정", "API est."),
                self.estimated_cost(&group.cost)
            ));
        }
        if let Some(diff) = change {
            pieces.push(analysis::change(diff));
        }
        let mut title = self.group_name(group, dimension);
        if dimension == Dimension::Session && self.prefs.show_agents && group.parent_id.is_some() {
            title = format!("↳ {title}");
        }
        let enabled = group.key != "unknown"
            && !(dimension == Dimension::Model && self.selection.model.is_some());
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut identity = DefaultHasher::new();
        key.hash(&mut identity);
        group.key.hash(&mut identity);
        Rank {
            identity: identity.finish(),
            title,
            subtitle: pieces.join(" · "),
            count: group.usage.total(),
            share: share(report.data.usage.total(), group.usage.total()).unwrap_or(0.),
            action: enabled.then(|| cmd(format!("usage/pick/{key}/{i}/{}", self.usage.generation))),
            detail: vec![],
            expanded: None,
            tint: if dimension == Dimension::Model {
                report
                    .model_order
                    .iter()
                    .position(|m| m == &group.key)
                    .map(|i| i.min(5))
            } else {
                None
            },
        }
    }

    pub(super) fn model_table(&self, panel: &mut Block, report: &Report, provider: &Provider) {
        let groups = report.groups(Dimension::Model);
        if groups.is_empty() {
            return;
        }
        // A model delta needs the same verified baseline as the chart.
        let changes = self
            .comparable_change(report, provider)
            .map(|_| &report.model_changes);
        let offset = start(self.usage.current.model_page, groups.len());
        panel
            .content
            .push(Item::Text(self.text("모델별 구성", "Models").into()));
        panel.content.push(Item::Ranking(
            groups
                .iter()
                .enumerate()
                .skip(offset)
                .take(PER_PAGE)
                .map(|(i, g)| {
                    self.rank(
                        report,
                        g,
                        Dimension::Model,
                        i,
                        changes.and_then(|deltas| deltas.get(&g.key)),
                    )
                })
                .collect(),
        ));
        self.pagination(panel, "models", offset, groups.len());
    }

    pub(super) fn project_table(&self, report: &Report, all: bool) -> Block {
        let groups = report.groups(Dimension::Project);
        let mut panel = block(
            if all {
                self.text("프로젝트", "Projects")
            } else {
                self.text("상위 프로젝트", "Top projects")
            },
            self.text(
                "선택 구간의 토큰 사용량 순",
                "Projects ranked by tokens in this period",
            ),
            true,
        );
        if all {
            panel.subtitle = self.list_summary(report);
        }

        let offset = if all {
            start(self.usage.current.project_page, groups.len())
        } else {
            0
        };
        if groups.is_empty() {
            panel.content.push(Item::Text(
                self.text(
                    "이 기간에 토큰이 기록된 프로젝트가 없습니다.",
                    "No projects with recorded tokens for this period.",
                )
                .into(),
            ));
        } else {
            panel.content.push(Item::Ranking(
                groups
                    .iter()
                    .enumerate()
                    .skip(offset)
                    .take(if all { PER_PAGE } else { 5 })
                    .map(|(i, g)| {
                        let mut row = self.rank(report, g, Dimension::Project, i, None);
                        if self.usage.lists.projects.get(i) == Some(&true) {
                            row.title.push_str(&format!(" · #{}", i + 1));
                        }
                        row
                    })
                    .collect(),
            ));
            if all {
                self.pagination(&mut panel, "projects", offset, groups.len());
            } else if groups.len() > 5 {
                panel.content.push(Item::Links(vec![link(
                    self.text("모든 프로젝트", "All projects"),
                    cmd("usage/projects"),
                    "list.bullet",
                )]));
            }
        }
        panel
    }

    fn list_summary(&self, report: &Report) -> String {
        // Standalone lists show the monitored account in the toolbar. The
        // token totals include other accounts recorded on this Mac as well.
        if report.selection.bucket.is_some() {
            return self.report_scope().into();
        }
        let total = self.list_total(report);
        if total.is_empty() {
            return total;
        }
        format!("{} · {total}", self.report_scope())
    }

    fn list_total(&self, report: &Report) -> String {
        if report.data.usage.total() == 0 {
            return if report.data.partial {
                self.text("일부 기록만 확인됨", "Incomplete records").into()
            } else {
                String::new()
            };
        }
        let mut label = format!(
            "{} {}",
            count(report.data.usage.total(), false),
            self.text("토큰", "tokens")
        );
        if report.data.partial {
            label += self.text(" · 일부 기록", " · partial history");
        }
        label
    }

    fn session_reference(&self, key: &str) -> Option<String> {
        let live = self
            .activity
            .current
            .sessions
            .iter()
            .find(|s| s.key == key && s.provider == self.source.as_str());
        let indexed = self
            .activity
            .current
            .catalog
            .iter()
            .find(|s| s.key == key && self.source == Source::Codex && !s.index_only);
        indexed
            .map(|s| &s.id)
            .or_else(|| live.map(|s| &s.id))
            .filter(|id| !id.is_empty())
            .cloned()
    }

    fn session_detail(
        &self,
        report: &Report,
        group: &Group,
        i: usize,
        selected: bool,
    ) -> Vec<Item> {
        let mut pieces = Vec::new();

        let p = &self.prefs;
        let source = self.session_reference(&group.key);
        pieces.push(Item::Text(
            if source.is_some() {
                self.text("세션 ID", "Session ID")
            } else {
                self.text("기기 세션 참조", "Local session reference")
            }
            .into(),
        ));
        pieces.push(Item::Identifier(
            source.unwrap_or_else(|| group.key.clone()),
        ));
        if p.show_time {
            pieces.push(field(
                self.text("시작", "Started"),
                self.time(Timestamp::from_millisecond(group.earliest_ms).ok()),
            ));
            pieces.push(field(
                self.text("최근 활동", "Last active"),
                self.session_info(group),
            ));
        }
        let u = group.usage;
        pieces.push(field(
            self.text("입력 · 출력", "Input · output"),
            format!("{} · {}", count(u.input, false), count(u.output, false)),
        ));
        if p.cached && u.input > 0 {
            pieces.push(field(
                self.text("캐시 입력 · 입력 중 비율", "Cached input · share of input"),
                format!(
                    "{} · {:.1}%",
                    count(u.cached, false),
                    100. * u.cached as f64 / u.input as f64
                ),
            ));
        }
        if p.show_images && self.source == Source::Codex {
            pieces.push(field(
                self.text("구간 내 이미지", "Images in interval"),
                count(group.images, false),
            ));
        }
        let mut models = group.models.iter().collect::<Vec<_>>();
        models.sort_by(|a, b| b.1.cmp(a.1).then(a.0.cmp(b.0)));
        for (name, n) in models {
            pieces.push(field(name, count(*n, false)));
        }
        let mut links = Vec::new();
        if !selected {
            links.push(link(
                self.text("세션 상세", "Session details"),
                cmd(format!("usage/pick/session/{i}/{}", self.usage.generation)),
                "arrow.up.right",
            ));
        } else if self.selection.project.is_some()
            || self.selection.model.is_some()
            || self.selection.bucket.is_some()
            || !self.selection.search.is_empty()
            || !matches!(self.selection.range, Range::Seven | Range::Thirty)
        {
            links.push(link(
                self.text("이 세션만 분석", "Analyze this session only"),
                cmd("usage/session-only"),
                "line.3.horizontal.decrease",
            ));
        }
        if self.chat_index_enabled()
            && self
                .activity
                .current
                .catalog
                .iter()
                .any(|s| s.key == group.key && !s.index_only)
        {
            links.push(link(
                self.text("원본 대화 열기", "Open chat"),
                cmd(format!("chat/{}", group.key)),
                "arrow.up.forward.app",
            ));
        }
        if !links.is_empty() {
            pieces.push(Item::Links(links));
        }
        if p.show_agents {
            let related = |id: &str, relation: &str, action: String| {
                let blocked = id == group.key || self.usage.visited(id);
                Item::Row(Row {
                    title: relation.into(),
                    detail: self.session_caption(report, id),
                    action: (!blocked).then(|| cmd(action)),
                })
            };
            if let Some(parent) = group.parent_id.as_deref() {
                pieces.push(related(
                    parent,
                    self.text("상위 세션", "Parent session"),
                    format!("usage/parent/session/{i}/{}", self.usage.generation),
                ));
            }
            if let Some(children) = report.data.children.get(&group.key) {
                for (j, key) in children.iter().enumerate() {
                    pieces.push(related(
                        key,
                        self.text("하위 에이전트", "Subagent"),
                        format!("usage/child/session/{i}/{}/{j}", self.usage.generation),
                    ));
                }
            }
        }
        pieces
    }

    pub(super) fn session_table(
        &self,
        page: &UsagePage,
        report: &Report,
        detail: Option<Detail>,
    ) -> Block {
        let screen = &self.usage.current;
        let sessions = report.groups(Dimension::Session);
        let matches = self.usage.lists.matches.as_deref();
        let length = matches.map_or(sessions.len(), <[usize]>::len);
        let selected = self.selection.session.is_some();
        let full = !self.search.is_empty() || selected || detail.is_some();
        let all = screen.more_sessions || full;
        let offset = if all {
            start(screen.session_page, length)
        } else {
            0
        };
        let title = if selected {
            self.text("선택한 세션", "Selected session")
        } else if full {
            self.text("세션", "Sessions")
        } else {
            self.text("상위 세션", "Top sessions")
        };
        let subtitle = if selected || !page.search_enabled {
            ""
        } else {
            self.text(
                "토큰 사용량 순 · ⌘F로 이름, ID, 날짜 검색",
                "Ranked by tokens · Search name, ID or date with ⌘F",
            )
        };
        let mut panel = block(title, subtitle, true);
        if matches.is_some() && !sessions.is_empty() {
            let total = self.list_total(report);
            let all = sessions.len();
            panel.subtitle = if self.prefs.ko {
                format!("{all}개 중 {length}개 일치 · 전체 세션 {total}")
            } else {
                format!("Showing {length} of {all} · {total} across all sessions")
            };
        } else if detail == Some(Detail::Sessions) {
            panel.subtitle = self.list_summary(report);
        }
        if length == 0 {
            panel.content.push(Item::Text(
                if self.search.is_empty() {
                    self.text(
                        "이 기간에 토큰이 기록된 세션이 없습니다.",
                        "No sessions with recorded tokens for this period.",
                    )
                } else {
                    self.text(
                        "일치하는 세션이 없습니다. 검색어를 바꾸거나 지우세요.",
                        "No matching sessions. Change or clear the search.",
                    )
                }
                .into(),
            ));
            if !self.search.is_empty() {
                panel.content.push(Item::Links(vec![link(
                    self.text("검색 지우기", "Clear search"),
                    Action::Search(String::new()),
                    "xmark.circle",
                )]));
            }
        } else {
            let rows = (offset..length)
                .take(if all { PER_PAGE } else { 5 })
                .map(|position| {
                    let i = matches.map_or(position, |ids| ids[position]);
                    let g = &sessions[i];
                    let mut row = self.rank(report, g, Dimension::Session, i, None);
                    if self.usage.lists.sessions.get(i) == Some(&true) {
                        row.title.push_str(&format!(" · #{}", i + 1));
                    }
                    if row.action.is_some() {
                        let expanded = selected || screen.sessions.contains(&g.key);
                        row.expanded = (!selected).then_some(expanded);
                        row.action = (!selected).then(|| {
                            cmd(format!(
                                "usage/expand/session/{i}/{}",
                                self.usage.generation
                            ))
                        });
                        if expanded {
                            row.detail = self.session_detail(report, g, i, selected);
                        }
                    }
                    row
                })
                .collect();
            panel.content.push(Item::Ranking(rows));
            if length > 5 && !full {
                panel.content.push(Item::Disclosure(Choice::command(
                    if all {
                        self.text("접기", "Show less")
                    } else {
                        self.text("더 보기", "Show more")
                    },
                    "usage/more",
                    all,
                )));
            }
            if all {
                self.pagination(&mut panel, "sessions", offset, length);
            }
        }
        panel
    }

    pub(super) fn older_chats(&self, page: &mut UsagePage) {
        if !self.chat_index_enabled()
            || self.selection.range != Range::All
            || self.selection.bucket.is_some()
            || self.selection.session.is_some()
            || self.selection.project.is_some()
            || self.selection.model.is_some()
        {
            return;
        }
        let matches = coderim_runtime::activity::matching_visible_chats(
            &self.activity.current.catalog,
            coderim_storage::DisplaySearch::localized(&self.search),
            &self.zone,
            self.prefs.show_projects,
            self.prefs.show_time,
        )
        .filter(|(_, s)| s.index_only);
        let catalog = coderim_runtime::activity::chat_page(
            matches,
            self.usage.current.index_page,
            std::num::NonZeroUsize::new(PER_PAGE).unwrap(),
        );
        if catalog.total == 0 {
            return;
        }
        let mut panel = block(
            self.text("이전 대화", "Older chats"),
            self.text(
                "Codex 색인 전용 · 기기 차트와 합계에서 제외",
                "Codex index only · excluded from local charts and totals",
            ),
            true,
        );
        for (i, item) in catalog.entries {
            let title = if item.title.is_empty() {
                format!("Codex {}", i + 1)
            } else {
                item.title.clone()
            };
            let mut pieces = vec![item.tokens.map_or_else(|| "—".into(), |n| count(n, false))];
            if self.prefs.show_time && item.at > 0 {
                pieces.push(self.time(Timestamp::from_millisecond(item.at).ok()));
            }
            if self.prefs.show_projects && !item.project.is_empty() {
                pieces.push(item.project.clone());
            }
            panel.content.push(Item::Row(Row {
                title,
                detail: pieces.join(" · "),
                action: Some(cmd(format!("chat/{}", item.key))),
            }));
        }
        self.pagination(&mut panel, "index", catalog.offset, catalog.total);
        page.sections.push(panel);
    }

    pub(super) fn calendar_table(&self, page: &mut UsagePage, provider: &Provider, now: Timestamp) {
        let mut panel = block(
            self.text("토큰 이력", "Token history"),
            self.text("이 Mac · 달력 기준", "This Mac · calendar periods"),
            true,
        );
        let mut rows = Vec::new();
        for (i, period) in Period::ALL.into_iter().enumerate() {
            let totals = self.local_period(provider, period, now);
            let key = if period == Period::AllTime {
                "all"
            } else {
                period.as_str()
            };
            let expanded = self.usage.current.periods.contains(&i);
            let mut detail = Vec::new();
            if let Some(u) = totals
                && expanded
            {
                detail.push(field(
                    self.text("입력", "Input"),
                    count(u.input_tokens, false),
                ));
                if self.prefs.cached {
                    detail.push(field(
                        self.text(
                            "캐시 입력 · 입력에 포함",
                            "Cached input · included in Input",
                        ),
                        count(u.cached_input_tokens, false),
                    ));
                }
                detail.push(field(
                    self.text("출력", "Output"),
                    count(u.output_tokens, false),
                ));
                detail.push(Item::Links(vec![link(
                    self.text("상세 보기", "View details"),
                    cmd(format!("usage/open/{key}")),
                    "arrow.up.right",
                )]));
            }
            if let Some(n) = totals {
                rows.push(Rank {
                    identity: period as u64,
                    title: self.period_label(period).into(),
                    subtitle: if self.partial_period(provider, period) {
                        self.text("일부 기록", "Partial history").into()
                    } else {
                        String::new()
                    },
                    count: n.total(),
                    share: -1.,
                    action: Some(cmd(format!("usage/period/{key}"))),
                    detail,
                    expanded: Some(expanded),
                    tint: None,
                });
            }
        }
        if rows.is_empty() {
            panel.content.push(Item::Text(
                self.text("확인된 기기 이력이 없습니다.", "No verified local history.")
                    .into(),
            ));
        } else {
            panel.content.push(Item::Ranking(rows));
        }
        page.sections.push(panel);
    }
}
