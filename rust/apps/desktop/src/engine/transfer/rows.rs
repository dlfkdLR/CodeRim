//! The comparison, retained histories and temporary revert copies share
//! one view model across Providers, General and Diagnostics.
use super::*;
use coderim_presentation::count;

impl App {
    fn reconnect_rows(&self, r: &mut view::Rows, providers: &[String]) {
        if !providers.is_empty() {
            r.info(
                "서비스 조회 재개",
                "Resume monitoring",
                self.text(
                    "제공업체 → 서비스에서 연결 설정을 확인하고 조회 재개를 누르세요.",
                    "Open Providers → service, review the connection and choose Resume monitoring.",
                ),
            );
        }
        if self.section == Section::Diagnostics && !self.transfer.showing() {
            for id in providers {
                if let Some(service) = contract::provider(id) {
                    r.cmd(
                        "조회 재개 설정",
                        "Review and resume",
                        service.display_name(),
                        format!("reconnect/{id}"),
                    );
                }
            }
        }
        r.info(
            "알림 다시 설정",
            "Review notification settings",
            self.text(
                "노치 → 작업 알림과 한도 알림에서 필요한 항목을 켜고 macOS의 승인을 확인하세요.",
                "Open Notch to enable task and limit alerts and review macOS permission.",
            ),
        );
        if providers.iter().any(|id| local_source(id).is_some()) {
            r.info(
                "계정 확인",
                "Review accounts",
                self.text(
                    "조회 재개 후 제공업체 → Codex 또는 Claude Code → 계정 관리에서 프로필을 확인하세요. 공식 로그인은 유지됩니다.",
                    "After resuming, check Providers → Codex or Claude Code → Manage accounts. Official logins stay unchanged.",
                ),
            );
        }
        if providers.iter().any(|id| id == "codex") {
            r.info(
                "계정 이력 · 선택 사항",
                "Optional account history",
                self.text(
                    "계정 이력 조회는 꺼집니다. 필요하면 제공업체 → Codex → ChatGPT 계정 이력 조회를 다시 켜세요.",
                    "Account history starts off. To opt in, open Providers → Codex → Read ChatGPT account history.",
                ),
            );
        }
        if providers.iter().any(|id| id == "claude") {
            r.info(
                "Claude Code 상태 줄",
                "Claude Code status line",
                self.text(
                    "기존 등록은 그대로입니다. 필요하면 제공업체 → Claude Code → Claude 상태 줄 연결을 선택하세요.",
                    "Existing registration stays unchanged. To connect, use Providers → Claude Code → Connect status line.",
                ),
            );
        }
        r.info(
            "로그인 시 실행과 CLI",
            "Login item and CLI",
            self.text(
                "등록을 변경하지 않습니다. 일반 → 로그인 시 실행과 진단 → CLI 설치 또는 링크 해제를 확인하세요.",
                "Registrations stay unchanged. Check General → Open at login and Diagnostics → Install CLI or Unlink CLI.",
            ),
        );
        r.info(
            "iPhone 공유",
            "iPhone sharing",
            self.text(
                "공유는 꺼집니다. 다시 연결하려면 일반 → iPhone을 여세요.",
                "Sharing starts off. To pair again, open General → iPhone.",
            ),
        );
    }

    fn history_origin(&self, imported: bool) -> &'static str {
        if imported {
            self.text("Swift 사본", "Swift copy")
        } else {
            self.text("시험판", "Preview")
        }
    }
    fn comparison_rows(
        &self,
        r: &mut view::Rows,
        c: &convert::Comparison,
        current: bool,
        original: bool,
    ) {
        let spans = |values: &[coderim_domain::Usage; 4]| {
            values
                .iter()
                .map(|v| count(v.total(), false))
                .collect::<Vec<_>>()
                .join(" / ")
        };
        r.info(
            "서비스 · 원본 버전",
            "Provider · schema",
            format!("{} · {}", c.source.as_str(), c.origin_version),
        );
        if original {
            r.info(
                "원본 · 오늘 / 주 / 월 / 전체",
                "Original · day / week / month / all",
                spans(&c.before.summary.totals),
            );
        }
        if current {
            r.info(
                "현재 · 오늘 / 주 / 월 / 전체",
                "Active · day / week / month / all",
                spans(&c.after.summary.totals),
            );
        } else {
            r.info(
                "복사본 · 오늘 / 주 / 월 / 전체",
                "Copy · day / week / month / all",
                spans(&c.after.summary.totals),
            );
        }
        r.info(
            "모델 / 프로젝트 / 세션 / 이미지",
            "Models / projects / sessions / images",
            format!(
                "{} / {} / {} / {}",
                c.after.models, c.after.projects, c.after.sessions, c.images
            ),
        );
        if original {
            r.info(
                "이벤트 / 과거 원본 없음 / 제외 / 판정 보류",
                "Events / legacy-only / excluded / uncertain",
                format!(
                    "{} / {} / {} / {}",
                    c.after.events, c.history_without_source, c.excluded, c.uncertain_ids
                ),
            );
        } else {
            r.info(
                "이벤트 / 제외",
                "Events / excluded",
                format!("{} / {}", c.after.events, c.excluded),
            );
            let files =
                |value: Option<u64>| value.map_or_else(|| "—".to_owned(), |v| v.to_string());
            r.info(
                "확인한 파일 / 읽지 못한 항목",
                "Files checked / unreadable",
                format!(
                    "{} / {}",
                    files(c.scanned_files),
                    files(c.unavailable_files)
                ),
            );
        }
        r.info(
            "이 시각까지 삭제",
            "Deleted through",
            self.time(
                c.cutoff_ms
                    .and_then(|ms| Timestamp::from_millisecond(ms).ok()),
            ),
        );
        if c.uncertain_ids > 0
            || c.after.summary.quality == coderim_domain::periods::Quality::Partial
        {
            r.info(
                "부분 기록",
                "Partial history",
                self.text(
                    "판정이 어려운 중복은 합산하지 않습니다.",
                    "Uncertain duplicates are excluded from totals.",
                ),
            );
        }
    }
    pub(in crate::engine) fn migration_rows(&self, r: &mut view::Rows) {
        if self.transfer.interrupted {
            r.info(
                "전환을 마치려면 다시 시작하세요.",
                "Restart to finish moving history.",
                self.text(
                    "시험판을 종료한 뒤 다시 여세요. 문제가 계속되면 --recover로 기록을 확인하세요.",
                    "Quit and reopen the preview. If the issue persists, inspect history with --recover.",
                ),
            );
            return;
        }
        if self.transfer.job.busy() {
            r.info(
                "기록 확인 중",
                "Checking history",
                self.text(
                    "기존 데이터는 변경하지 않습니다.",
                    "The original files stay unchanged.",
                ),
            );
            if !self.transfer.committing {
                r.cmd("취소", "Cancel", "", "import-cancel");
            }
            return;
        }
        if let Some(review) = &self.transfer.review {
            let report = review.report();
            let exchange = review.exchange();
            let restoring = review.choices.is_none();
            let as_of = self.time(Timestamp::from_millisecond(report.as_of_ms).ok());
            if restoring {
                r.info("보관 기록 복귀 미리보기", "Retained history preview", as_of);
            } else {
                r.info("2.1.41 이전 미리보기", "2.1.41 migration preview", as_of);
            }
            if let Some(compare) = exchange {
                r.cmd(
                    "현재 기록 유지",
                    "Keep current history",
                    self.text(
                        "전환하지 않고 비교를 마칩니다.",
                        "Close the comparison without switching.",
                    ),
                    "import-cancel",
                );
                r.info(
                    "현재 기록 · 보관 공간",
                    "Current history · retained size",
                    format!(
                        "{} B · {}",
                        count(
                            i64::try_from(compare.retained_bytes()).unwrap_or(i64::MAX),
                            false
                        ),
                        self.text("직접 삭제할 때까지 보관", "Kept until you delete it")
                    ),
                );
                if compare.active.is_empty() {
                    r.info(
                        "현재 기록",
                        "Current history",
                        self.text("집계된 기록 없음", "No local records"),
                    );
                }
                for c in &compare.active {
                    self.comparison_rows(r, c, true, false);
                }
                r.info("전환할 기록", "History to activate",
                    self.text("두 기록을 합치지 않습니다. 선택한 기록만 앱과 CLI, 위젯에 표시합니다.",
                        "Only the selected history will appear in the app, CLI and widgets. Totals stay separate."));
            }
            for c in &report.comparisons {
                self.comparison_rows(r, c, false, !restoring);
            }
            if review.choices.as_ref().is_some_and(|v| v.has_settings) {
                r.info(
                    "이전할 설정",
                    "Settings to import",
                    self.text(
                        "서비스 순서·음소거·주 시작일·표시 옵션",
                        "Provider order, mute, start of week and display preferences",
                    ),
                );
            }
            r.info(
                "조회 일시 중지",
                "Paused providers",
                review.next.ordered.join(", "),
            );
            if exchange.is_some() {
                r.info("전환 후 확인", "After switching", self.text(
                    "조회·휴대폰 공유·알림을 중지합니다. 로그인, 자동 실행, CLI와 위젯 등록은 유지합니다.",
                    "Monitoring, phone sharing and alerts pause. Logins, login items, CLI and widget registrations stay unchanged."));
            } else {
                r.info(
                    "재연결 필요",
                    "Reconnect separately",
                    self.text(
                        "계정, 전화, 자동 실행, CLI와 Claude 등록은 변경하지 않습니다.",
                        "Accounts, phone, login items, CLI and Claude registration stay separate.",
                    ),
                );
            }
            if self.paths.profile == Profile::Mac {
                self.reconnect_rows(r, &review.next.ordered);
            }
            if let Some(settings) = &review.choices
                && !settings.unsupported.is_empty()
            {
                r.info(
                    "제외할 서비스 설정",
                    "Unrecognized settings",
                    settings.unsupported.join(", "),
                );
            }
            if exchange.is_some_and(|r| r.blocked) {
                r.info("기록 삭제 기준 충돌", "Deletion conflict", self.text(
                    "이미 지운 기록이 다시 나타날 수 있어 전환할 수 없습니다. 현재 기록을 유지하고 보관본을 확인하세요.",
                    "Switching could restore deleted records. Keep current history and review the retained copy."));
            } else if !report.unsupported.is_empty() {
                r.info(
                    "지원하지 않는 기록",
                    "Unsupported history",
                    report.unsupported.join(", "),
                );
            } else if exchange.is_some() {
                r.cmd(
                    "현재 기록을 보관하고 전환",
                    "Activate verified copies and retain current history",
                    self.text(
                        "양쪽 기록과 설정을 다시 확인한 뒤 전환합니다.",
                        "Recheck both histories and settings before switching.",
                    ),
                    "import-apply",
                );
            } else {
                r.cmd(
                    "복사본 활성화",
                    "Activate verified copies",
                    self.text(
                        "기존 앱을 종료했으며 원본 변경 여부를 다시 확인합니다.",
                        "I closed the previous app. Recheck the sources before switching.",
                    ),
                    "import-apply",
                );
                r.cmd(
                    "취소하여 복사본 폐기",
                    "Cancel and discard copies",
                    "",
                    "import-cancel",
                );
            }
            return;
        }
        let active = self.paths.root.join(convert::ACTIVE);
        let mac = self.paths.profile == Profile::Mac;
        if mac && self.section == Section::General && (active.exists() || !self.services.is_empty())
        {
            r.row(
                self.text("사용 중인 기록", "Active history"),
                format!(
                    "{} · {}",
                    self.history_origin(active.join("migration.json").is_file()),
                    self.text(
                        "진단에서 이전 및 복구",
                        "History migration and recovery in Diagnostics"
                    )
                ),
                Some(Action::OpenSection(Section::Diagnostics)),
            );
            return;
        }
        if self.prefs.privacy {
            if mac {
                r.info(
                    "기록 이전 및 복구",
                    "History migration and recovery",
                    self.text(
                        "화면 공유 모드를 끄면 기록을 비교할 수 있습니다.",
                        "Turn off screen sharing mode to compare histories.",
                    ),
                );
            }
            return;
        }
        if mac {
            if self.section == Section::Diagnostics {
                let paused: Vec<_> = self
                    .prefs
                    .ordered
                    .iter()
                    .filter(|id| self.prefs.monitors[*id].paused)
                    .cloned()
                    .collect();
                if !paused.is_empty() {
                    r.info("조회 일시 중지", "Paused providers", paused.join(", "));
                    self.reconnect_rows(r, &paused);
                }
            }
            if !self.incomplete_clear.is_empty() || !self.clearing.is_empty() {
                r.info(
                    "기록 이전 및 복구",
                    "History migration and recovery",
                    self.text(
                        "진단에서 기록 삭제를 마친 뒤 다시 시도하세요.",
                        "Finish clearing history in Diagnostics, then retry.",
                    ),
                );
                return;
            }
            if self.transfer_busy() {
                r.info(
                    "기록 이전 및 복구",
                    "History migration and recovery",
                    self.text(
                        "진행 중인 조회나 연결을 마친 뒤 다시 시도하세요.",
                        "Finish pending refreshes or connections, then retry.",
                    ),
                );
                return;
            }
            if active.exists() || !self.services.is_empty() {
                r.cmd(
                    "기록 이전 및 복구",
                    "History migration and recovery",
                    self.text(
                        "현재 기록을 유지한 채 Swift 기록과 비교합니다.",
                        "Compare with Swift history while keeping current records.",
                    ),
                    "import",
                );
                r.info(
                    "사용 중인 기록",
                    "Active history",
                    self.history_origin(active.join("migration.json").is_file()),
                );
            } else {
                r.cmd(
                    "Swift 기록 이전 검토",
                    "Review Swift migration",
                    self.text(
                        "2.1.41 원본을 보존하고 복사본을 검토합니다.",
                        "Preview copies without changing the 2.1.41 originals.",
                    ),
                    "import",
                );
                r.cmd(
                    "새로 시작",
                    "Start fresh",
                    self.text(
                        "기록이나 서비스 없이 시작합니다. 나중에 제공업체에서 추가하세요.",
                        "Start empty. Add services later in Providers.",
                    ),
                    "import-start",
                );
            }
            for (index, item) in self.transfer.kept.iter().enumerate() {
                let created = self.time(Timestamp::from_second(item.created_at).ok());
                let size = count(i64::try_from(item.bytes()).unwrap_or(i64::MAX), true);
                r.info(
                    "보관 기록 · 직접 삭제할 때까지 유지",
                    "Retained until you delete it",
                    format!(
                        "#{} · {} · {size} B · {created}",
                        index + 1,
                        self.history_origin(item.imported())
                    ),
                );
                if item.blocked {
                    r.info("보관본 복귀 중지", "Restore blocked", self.text(
                        "보관본이 변경되거나 손상되어 삭제를 반영하지 못했습니다. 이 보관본만 삭제할 수 있습니다.",
                        "A changed or damaged copy could not be cleared. Only this retained history can be discarded."));
                } else {
                    r.cmd(
                    "보관 기록 비교 및 복귀",
                    "Compare and restore retained history",
                    self.text(
                        "현재 기록도 보관합니다. 조회와 알림은 다시 확인하세요.",
                        "Keep current records too. Review monitoring and alerts before resuming.",
                    ),
                    format!("import-restore/{}", item.id),
                );
                }
                r.cmd(
                    "이 보관본 삭제",
                    "Delete this retained history",
                    self.text(
                        "이 보관본의 모든 서비스 기록만 삭제합니다.",
                        "Deletes every provider in this copy only.",
                    ),
                    format!("import-discard/{}", item.id),
                );
            }
        }
        if !self.transfer.copies.is_empty() {
            for (i, copy) in self.transfer.copies.iter().enumerate() {
                let expires = self.time(Timestamp::from_second(copy.expires_at).ok());
                let size = count(i64::try_from(copy.bytes).unwrap_or(i64::MAX), true);
                r.info(
                    "비활성 복구 사본",
                    "Inactive recovery copy",
                    format!(
                        "#{} · {size} B · {} {expires}",
                        i + 1,
                        self.text("자동 삭제", "Deletes")
                    ),
                );
            }
            if !self.transfer.pruning {
                r.cmd(
                    "복구 사본 모두 삭제",
                    "Delete all inactive copies",
                    self.text(
                        "기존 설치와 현재 사용 중인 기록은 유지합니다.",
                        "Keeps the original installation and active history.",
                    ),
                    "import-purge",
                );
            }
        }
        if !active.exists() {
            if !mac && self.services.is_empty() {
                r.cmd(
                    "2.1.41 기록 이전",
                    "Import 2.1.41 history",
                    self.text(
                        "원본은 보존하고 복사본을 검토합니다.",
                        "Preview copies without changing the originals.",
                    ),
                    "import",
                );
            }
            return;
        }
        if let Some(loaded) = &self.transfer.recovered {
            for row in loaded {
                if let Some(local) = &row.local_usage {
                    let value = local
                        .totals
                        .get(&contract::Period::AllTime)
                        .map(|s| count(s.total(), false))
                        .unwrap_or_else(|| "—".into());
                    r.info(
                        "읽기 전용 복구",
                        "Read-only recovery",
                        format!("{} · {} · {}", row.name, value, self.time(local.updated_at)),
                    );
                }
            }
            r.cmd("복구 결과 닫기", "Close recovery", "", "import-close");
        } else {
            r.cmd(
                "기록 읽기 전용 복구",
                "Read-only recovery",
                self.text(
                    "기기 데이터베이스 무결성과 전체 합계 확인",
                    "Check local database integrity and lifetime totals",
                ),
                "import-read",
            );
        }
        if self.transfer.kept.is_empty() && active.join("migration.json").is_file() {
            r.cmd(
                "이전 되돌리기",
                "Revert migration",
                self.text(
                    "추가 기록·삭제가 있으면 중지합니다.",
                    "Stops if history or deletion criteria changed.",
                ),
                "import-rollback",
            );
        }
    }
}
