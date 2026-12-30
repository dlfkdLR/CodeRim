//! Search public setting names and localized aliases. Never index account labels,
//! file paths, relay names, status messages or other user-supplied details.
use super::*;

fn joined(value: &str) -> String {
    value.chars().filter(|c| c.is_alphanumeric()).collect()
}

const SESSION_TERMS: &str = "세션 대화 작업 sessions chats tasks";

fn keywords(action: Option<&Action>) -> &'static str {
    match action {
        Some(Action::OpenAccounts(id)) if id == "codex" => {
            "codex 코덱스 계정 관리 사용량 보기 로그인 프로필 view usage accounts manage login profiles"
        }
        Some(Action::OpenAccounts(_)) => {
            "claude code 클로드 코드 계정 관리 사용량 보기 로그인 프로필 view usage accounts manage login profiles"
        }
        Some(Action::SelectProvider(id)) if id == "codex" => {
            "codex 코덱스 설정 연결 해제 모니터링 중지 계정 한도 조회 계정 이력 chatgpt setup settings disconnect stop monitoring check account limits history"
        }
        Some(Action::SelectProvider(_)) => {
            "claude code 클로드 코드 설정 연결 해제 모니터링 중지 계정 한도 조회 상태 줄 setup settings disconnect stop monitoring check account limits status line"
        }
        Some(Action::OpenSection(Section::Providers)) => {
            "providers services 연결 제공업체 서비스 추가"
        }
        Some(Action::OpenSection(Section::Notch)) => {
            "notch notification alert banner sound ring show hide services 노치 표시 숨기기 서비스 알림 소리 배너 한도 음소거"
        }
        Some(Action::OpenSection(Section::Diagnostics)) => {
            "진단 기록 복구 데이터 지우기 history migration recovery restore diagnostics logs cli"
        }
        Some(Action::OpenSection(Section::Usage)) => {
            "usage analytics tokens 사용량 분석 토큰 프로젝트 세션"
        }
        Some(Action::OpenSection(Section::Information)) => {
            "version help about information 버전 정보 도움말"
        }
        Some(Action::CheckUpdates) => {
            "update check sparkle automatic updates install download notify manual 업데이트 확인 자동 설치 다운로드 새 버전 알림 수동"
        }
        Some(Action::Command(key)) => match key.as_str() {
            "login" | "login-settings" => "로그인 시작 자동 실행 open at login launch startup",
            "language" => "언어 한국어 영어 language korean english",
            "cadence" => "새로고침 주기 자동 수동 refresh interval manual",
            "phone-pair" | "phone-qr" => "아이폰 공유 연결 스캔 phone pair qr share",
            "phone-relay" => "릴레이 주소 relay origin",
            "phone-name" => "컴퓨터 이름 computer name",
            "phone-titles" => "아이폰 작업 제목 공유 대화 share phone task titles",
            "phone-disconnect" => "아이폰 공유 해제 stop sharing phone disconnect",
            "phone-restore" => "아이폰 공유 복원 restore phone pairing",
            "phone-preview" => "미리보기 아이폰 공유 preview shared data",
            "detail" => "상세 분석 보기 analytics details",
            "cost" => "비용 가격 예상 API estimated cost price",
            "projects" => "프로젝트 projects analytics",
            "sessions" => SESSION_TERMS,
            "agents" => "에이전트 agents",
            "images" => "이미지 개수 image counts",
            "extra" => "한도 추가 표시 extra limits",
            "credits" => "초기화 크레딧 reset credits",
            "motion" => "동작 줄이기 애니메이션 접근성 reduce motion animation accessibility",
            "week" => "시작 요일 월요일 일요일 week start sunday monday",
            "compact" => "숫자 축약 compact counts",
            "cached" => "캐시 입력 표시 cached input",
            "time" => "측정 시간 시각 measurement timestamps",
            "import" => "사용 기록 이전 복원 history migration swift",
            "detect-local" => "이 mac 로그인 로컬 감지 다시 확인 local detect sign in check again",
            _ => "",
        },
        _ => "",
    }
}

impl App {
    pub(super) fn settings_matches(&self, r: &mut Rows) {
        // The ordinary controls also appear in filtered results, including
        // controls inside closed groups. Search never alters disclosure state.
        r.group("바로가기", "Shortcuts");
        if ["codex", "claude"]
            .iter()
            .any(|id| self.can_check_local(id))
            && !r
                .list
                .iter()
                .any(|r| matches!(&r.action,Some(Action::Command(k)) if k=="detect-local"))
        {
            r.cmd(
                "로컬 로그인 감지",
                "Detect local sign-ins",
                self.text(
                    "이 Mac의 로그인과 새 사용 기록을 확인합니다.",
                    "Look for sign-ins and new local services on this Mac.",
                ),
                "detect-local",
            );
        }
        // Offer setup directly for either tool, including one not yet found.
        // Finding a shortcut never registers the service.
        for id in ["codex", "claude"] {
            if self.clear_pending(id) {
                continue;
            }
            if r.list
                .iter()
                .any(|r| matches!(r.action.as_ref(),Some(Action::SelectProvider(key)) if key == id))
            {
                continue;
            }
            let Some(provider) = contract::provider(id) else {
                continue;
            };
            let name = provider.display_name();
            r.row(
                if !self.prefs.ko && !self.services.contains_key(id) {
                    format!("Set up {name}")
                } else {
                    format!("{name} {}", self.text("설정", "settings"))
                },
                self.local_setup_hint(id).unwrap_or_else(|| {
                    self.text("기기 사용량과 계정 한도", "Device usage and account limits")
                }),
                Some(Action::SelectProvider(id.into())),
            );
        }
        for section in [Section::Usage, Section::Diagnostics, Section::Information] {
            if r.list
                .iter()
                .any(|r| r.action == Some(Action::OpenSection(section)))
            {
                continue;
            }
            r.row(
                section.title(self.prefs.ko),
                "",
                Some(Action::OpenSection(section)),
            );
        }
        let query = self.search.to_lowercase();
        let collection = ["수집", "기기", "collect", "device"]
            .iter()
            .any(|term| query.contains(term));
        let mut group = "";
        let mut first = true;
        let groups = std::mem::take(&mut r.form.groups);
        let switches = std::mem::take(&mut r.form.switches);
        for (i, row) in std::mem::take(&mut r.list).into_iter().enumerate() {
            if let Some(heading) = groups.get(&i) {
                group = heading;
                first = true;
            }
            let terms = if row.title == self.text("iPhone 작업 제목", "Task titles on iPhone") {
                SESSION_TERMS
            } else {
                keywords(row.action.as_ref())
            };
            // “Codex usage” should go straight to the available usage page.
            // Include collection settings for setup or explicit device terms.
            let device = match row.action.as_ref() {
                Some(Action::SelectProvider(id))
                    if collection || !self.services.contains_key(id) =>
                {
                    "이 기기에서 사용량 수집 collect device usage"
                }
                _ => "",
            };
            let discovery = match row.action.as_ref() {
                Some(Action::SelectProvider(id)) if self.can_choose_discovery(id) => {
                    "이 Mac에서 자동 감지 끄기 켜기 local automatic detection detect automatically disable"
                }
                // Disconnect prevents automatic registration. Direct users
                // back to the setup page without re-enabling the service.
                Some(Action::SelectProvider(id)) if self.disconnected_local(id) => {
                    "다시 연결 재연결 자동 감지 reconnect automatic detection detect automatically"
                }
                _ => "",
            };
            let labels =
                format!("{group} {} {terms} {device} {discovery}", row.title).to_lowercase();
            let compact = joined(&labels);
            if !query.split_whitespace().all(|word| {
                let clean = joined(word);
                labels.contains(word) || (!clean.is_empty() && compact.contains(&clean))
            }) {
                continue;
            }
            let index = r.list.len();
            if first && !group.is_empty() {
                r.form.groups.insert(index, group.into());
                first = false;
            }
            if let Some(value) = switches.get(&i) {
                r.form.switches.insert(index, *value);
            }
            r.list.push(row);
        }
        if r.list.is_empty() {
            r.info(
                "일치하는 설정 없음",
                "No matching settings",
                self.text(
                    "다른 검색어를 입력하거나 Esc로 검색을 지우세요.",
                    "Try a different term or press Esc to clear the search.",
                ),
            );
        }
    }
}
