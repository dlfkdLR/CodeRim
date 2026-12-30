//! General settings and on-device service overview.
use super::*;

impl App {
    pub(super) fn disconnected_local(&self, id: &str) -> bool {
        local_source(id).is_some()
            && !self.services.contains_key(id)
            && self.prefs.monitors.contains_key(id)
    }

    pub(super) fn local_setup_hint(&self, id: &str) -> Option<&'static str> {
        if self.disconnected_local(id) {
            // A saved CLI path can also create a monitor before the first connection.
            Some(self.text(
                "연결 안 됨 · 설정에서 직접 연결하세요.",
                "Not connected. Open settings to connect.",
            ))
        } else if self.prefs.detection_disabled.iter().any(|key| key == id) {
            Some(self.text("자동 감지 꺼짐", "Automatic detection off"))
        } else {
            None
        }
    }

    fn detection_hint(&self, tools: &str) -> String {
        match (self.prefs.ko, self.prefs.cadence == Cadence::Manual) {
            (true, true) => {
                format!("{tools}에 로그인하거나 첫 작업을 시작한 뒤 다시 확인하세요.")
            }
            (false, true) => format!("Sign in or start a task in {tools}, then check again."),
            (true, false) => {
                format!("{tools}에 로그인하거나 첫 작업을 시작하면 자동으로 감지합니다.")
            }
            (false, false) => {
                format!("CodeRim automatically detects {tools} when you sign in or start a task.")
            }
        }
    }

    fn local_overview(&self, r: &mut Rows) {
        let mut found = false;
        for id in &self.prefs.ordered {
            if local_source(id).is_none() || !self.services.contains_key(id) {
                continue;
            }
            if !found {
                r.group("이 Mac", "On this Mac");
                found = true;
            }
            let name = contract::provider(id).map_or(id.as_str(), |d| d.display_name());
            if self.clear_pending(id) {
                // A Usage route cannot select a source being cleared. Keep its
                // identity visible and take the user directly to recovery.
                r.row(
                    name,
                    if self.incomplete_clear.contains(id) {
                        self.text(
                            "기록 삭제가 중단됐습니다. 진단에서 다시 시도하세요.",
                            "Deletion interrupted. Retry in Diagnostics.",
                        )
                    } else {
                        self.text(
                            "기록 삭제 중입니다. 진단에서 상태를 확인하세요.",
                            "Deleting history. Check progress in Diagnostics.",
                        )
                    },
                    Some(Action::OpenSection(Section::Diagnostics)),
                );
                continue;
            }
            // The CLI profile window cannot complete ChatGPT history setup.
            // A history-only service opens the relevant provider controls.
            let manage_settings = self.prefs.monitors.get(id).is_some_and(|m| m.paused)
                || (!self.prefs.collects(id) && !self.prefs.allows_limits(id));
            let action = if manage_settings {
                Action::SelectProvider(id.clone())
            } else {
                Action::OpenAccounts(id.clone())
            };
            r.row(name, self.monitored_label(id), Some(action));
        }
        // If registration could change a paired device's data, still show
        // that local activity was found and let the user review the connection.
        for id in ["codex", "claude"] {
            if self.services.contains_key(id) || !self.local_profiles.available(id) {
                continue;
            }
            if !found {
                r.group("이 Mac", "On this Mac");
                found = true;
            }
            let name = contract::provider(id).map_or(id, |d| d.display_name());
            r.row(
                name,
                self.text(
                    "기기에서 발견됨 · 연결 설정 확인",
                    "Detected on this Mac · Review connection",
                ),
                Some(Action::SelectProvider(id.into())),
            );
        }
        if !found {
            r.group("시작하기", "Get started");
            let codex = self.may_detect_new("codex");
            let claude = self.may_detect_new("claude");
            let checking = ["codex", "claude"].into_iter().any(|id| {
                self.may_detect_new(id)
                    && (self.local_profiles.checking(id) || !self.local_profiles.checked(id))
            });
            if checking {
                r.info(
                    "이 Mac 확인 중…",
                    "Checking this Mac…",
                    match (codex, claude) {
                        (false, true) => "Claude Code",
                        (true, false) => "Codex",
                        _ => "Codex · Claude Code",
                    },
                );
            } else {
                let problem = ["codex", "claude"]
                    .into_iter()
                    .filter(|id| self.may_detect_new(id))
                    .find_map(|id| self.login_problem(id).map(|help| (id, help)));
                if let Some(id) = ["codex", "claude"]
                    .into_iter()
                    .find(|id| self.may_detect_new(id) && self.local_profiles.incomplete(id))
                {
                    let tool = if id == "codex" {
                        "Codex"
                    } else {
                        "Claude Code"
                    };
                    r.cmd(
                        "기기 기록 확인 미완료", "Local check incomplete",
                        if self.prefs.ko {
                            format!("{tool} 기록을 다시 확인하거나 아래 설정에서 기록만 사용을 선택하세요.")
                        } else {
                            format!("Retry the {tool} check or choose Use logs only in its setup below.")
                        }, "detect-local",
                    );
                } else if let Some((id, help)) = problem {
                    if id == "codex" {
                        r.cmd(
                            "Codex 로그인 확인 불가",
                            "Couldn’t check Codex sign-in",
                            help,
                            "detect-local",
                        );
                    } else {
                        r.cmd(
                            "Claude Code 로그인 확인 불가",
                            "Couldn’t check Claude Code sign-in",
                            help,
                            "detect-local",
                        );
                    }
                } else if self.local_profiles.enabled() {
                    let tools = match (codex, claude) {
                        (true, true) => {
                            Some(self.text("Codex 또는 Claude Code", "Codex or Claude Code"))
                        }
                        (true, false) => Some("Codex"),
                        (false, true) => Some("Claude Code"),
                        (false, false) => None,
                    };
                    if let Some(tools) = tools {
                        r.cmd(
                            "이 Mac에서 찾은 서비스 없음",
                            "No local services detected",
                            self.detection_hint(tools),
                            "detect-local",
                        );
                    } else {
                        r.info(
                            "자동 감지 꺼짐",
                            "Automatic detection off",
                            if self.can_choose_discovery("codex")
                                || self.can_choose_discovery("claude")
                            {
                                self.text(
                                    "아래 설정에서 자동 감지를 켜거나 서비스를 직접 연결하세요.",
                                    "Open a tool below to enable detection or connect it manually.",
                                )
                            } else {
                                self.text(
                                    "다시 사용할 도구를 아래에서 선택하고 연결하세요.",
                                    "Choose a tool below to reconnect it.",
                                )
                            },
                        );
                    }
                }
                // Either tool can be the first one used. Setup is optional
                // and does not by itself start monitoring or checking limits.
                for (id, title) in [
                    ("codex", self.text("Codex 설정", "Set up Codex")),
                    (
                        "claude",
                        self.text("Claude Code 설정", "Set up Claude Code"),
                    ),
                ] {
                    r.row(
                        title,
                        self.local_setup_hint(id).unwrap_or_default(),
                        Some(Action::SelectProvider(id.into())),
                    );
                }
            }
        }
        r.row(
            if found {
                self.text("서비스 설정", "Provider settings")
            } else {
                self.text("제공업체 둘러보기", "Browse providers")
            },
            if found {
                self.text(
                    "사용량 수집, 한도 조회, 서비스 추가",
                    "Usage, account limits and new connections",
                )
            } else {
                ""
            },
            Some(Action::OpenSection(Section::Providers)),
        );
    }

    pub(super) fn general(&self, r: &mut Rows) {
        let p = &self.prefs;
        let mac = self.paths.profile == Profile::Mac;
        if mac {
            self.local_overview(r);
        }
        r.group("앱", "Application");
        r.toggle(
            "로그인 시 실행",
            "Open at login",
            p.launch_at_login,
            "login",
        );
        if mac && self.login_pending {
            r.cmd(
                "승인 대기 중",
                "Approval pending",
                self.text(
                    "시스템 설정의 로그인 항목에서 CodeRim을 허용하세요.",
                    "Allow CodeRim in System Settings → Login Items.",
                ),
                "login-settings",
            );
        }
        r.cmd("새로고침", "Refresh interval", self.cadence(), "cadence");
        r.cmd(
            "언어",
            "Language",
            self.text("한국어", "English"),
            "language",
        );
        if p.cadence == Cadence::Manual {
            r.info(
                "수동 조회",
                "Manual refresh",
                if mac {
                    self.text(
                        "직접 새로고침할 때만 한도를 조회합니다. 작업 감시와 iPhone 공유는 별도 설정을 따릅니다.",
                        "Refresh to check limits. Task monitoring and iPhone sharing keep their own settings.",
                    )
                } else {
                    self.text("백그라운드에서 서비스 요청을 보내지 않습니다.", "No background service requests.")
                },
            );
        }
        if mac {
            if let Some(automatic) = self.automatic_updates {
                use coderim_presentation::focus::UpdateMode;
                let help = match automatic {
                    UpdateMode::Manual => self.text(
                        "직접 확인할 때만 새 버전을 찾습니다.",
                        "Check only when you choose Check now.",
                    ),
                    UpdateMode::Notify => self.text(
                        "매일 확인하고 다운로드 전에 알려줍니다.",
                        "Check daily and ask before downloading.",
                    ),
                    UpdateMode::Install => self.text(
                        "매일 확인하고 앱을 종료할 때 설치합니다.",
                        "Check daily and install on quit.",
                    ),
                };
                r.row(
                    self.text("앱 업데이트", "App updates"),
                    help,
                    Some(Action::CheckUpdates),
                );
            } else {
                r.row(
                    self.text("업데이트 확인", "Check for updates"),
                    self.update_channel(),
                    Some(Action::CheckUpdates),
                );
            }
            r.group("개인 설정", "Preferences");
            r.row(
                self.text("노치와 알림", "Notch and notifications"),
                format!(
                    "{} · {}",
                    if p.visible {
                        self.text("노치 표시", "Notch visible")
                    } else {
                        self.text("노치 숨김", "Notch hidden")
                    },
                    match (p.completion, p.thresholds) {
                        (true, true) => self.text("작업 및 한도 알림", "Task and limit alerts"),
                        (true, false) => self.text("작업 알림", "Task alerts"),
                        (false, true) => self.text("한도 알림", "Limit alerts"),
                        _ => self.text("알림 꺼짐", "Alerts off"),
                    }
                ),
                Some(Action::OpenSection(Section::Notch)),
            );
            r.toggle("동작 줄이기", "Reduce motion", p.reduce_motion, "motion");
        }
        if !mac
            || p.mobile_paired
            || self.mobile.client.is_pairing()
            || self.disclosure(
                r,
                "phone",
                "iPhone 공유",
                "iPhone sharing",
                self.text("연결 및 공유 설정", "Pairing and sharing settings"),
            )
        {
            if !mac
                || p.mobile_paired
                || self.mobile.client.is_pairing()
                || !self.search.trim().is_empty()
            {
                r.group("iPhone", "iPhone");
            }
            self.phone_rows(r);
        }
        if !mac
            || self.disclosure(
                r,
                "display",
                "사용량 표시",
                "Usage display",
                self.text(
                    "주 시작일, 숫자 형식, 캐시, 측정 시각",
                    "Week, number format, cached input and timestamps",
                ),
            )
        {
            if !mac || !self.search.trim().is_empty() {
                r.group("사용량과 표시 형식", "Usage and display");
            }
            r.cmd(
                "한 주 시작",
                "Start of week",
                if p.week == WeekStart::Monday {
                    self.text("월요일", "Monday")
                } else {
                    self.text("일요일", "Sunday")
                },
                "week",
            );
            r.toggle("큰 숫자 축약", "Compact counts", p.compact, "compact");
            r.toggle("캐시 입력 표시", "Show cached input", p.cached, "cached");
            r.toggle(
                "측정 시각 표시",
                "Show measurement times",
                p.show_time,
                "time",
            );
        }
        if mac {
            if self.disclosure(
                r,
                "advanced",
                "분석과 한도 표시",
                "Analytics and limits",
                self.text("전체 서비스에 적용", "Applies to all services"),
            ) {
                r.group(
                    "분석과 한도 · 전체 서비스",
                    "Analytics and limits · all services",
                );
                self.analysis_preferences(r);
            }
            r.group("사용 기록", "Usage history");
            self.migration_rows(r);
            r.form.searchable_settings = true;
            if !self.search.trim().is_empty() {
                self.settings_matches(r);
            }
        } else {
            r.group("접근성", "Accessibility");
            r.toggle("동작 줄이기", "Reduce motion", p.reduce_motion, "motion");
        }
    }
}
