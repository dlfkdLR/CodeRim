# 구현 구조와 초기 제안 15건

[비교 요약](README.md) · [사용자 동작 113개](workflows.md) · [초기 제안](../recommendations.md) · [단계별 검증 대장](../coverage.md)

**Rust가 수집부터 화면에 보낼 값까지 담당한다. macOS의 로그인 항목, 업데이트, WidgetKit 연동에는 Swift가 남아 있다.** 원래 제안했던 제거 네 건 중 지금 쓰던 동작을 의도적으로 덜어낸 대표 사례는 한 번에 여러 단계를 넘을 때 발생하는 중복 경고다. 노치 임시 고정, 다른 계정 한도만 보기, 시간별 분석과 비용 차트는 그 제거 목록에 없었다.

## 같은 작업이 지나가는 코드

| 단계 | Swift 2.1.41 | Rust Preview |
|---|---|---|
| 앱을 열고 화면을 갱신 | [SwiftUI 앱](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/CodeRimApp.swift#L15)이 [환경설정](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/AppPreferences.swift#L3)·[사용량](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/UsageStore.swift#L7)·[노치](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift#L8)를 연결한다. [AppKit 창](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsWindowController.swift#L9)이 설정을 띄운다. | [실행 진입점](../../../rust/apps/desktop/src/main.rs#L15)에서 [앱 내부 작업 스레드](../../../rust/apps/desktop/src/engine/mod.rs#L529)를 시작한다. [사용자 입력 처리](../../../rust/apps/desktop/src/engine/actions.rs#L29)와 [화면 상태 구성](../../../rust/apps/desktop/src/engine/view.rs#L114)을 거쳐 메인 스레드의 [AppKit 화면](../../../rust/platform/macos/src/native/mod.rs#L411)을 갱신한다. |
| 로컬 로그를 읽고 합산 | [수집기](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Sources/CodexUsageCollector.swift#L40)와 [SQLite 저장소](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Persistence/SQLiteDatabase.swift#L71)가 처리하고 [UsageStore](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/UsageStore.swift#L218)가 완료 시각과 분석을 갱신한다. | [이력 갱신](../../../rust/crates/runtime/src/history.rs#L114)과 [파일별 수집](../../../rust/crates/storage/src/collect.rs#L262)을 분리했다. [세션 상태 판독](../../../rust/crates/runtime/src/activity.rs#L606)은 별도다. 토큰 합계가 맞아도 완료를 놓칠 수 있는 이유다. |
| 한도를 읽고 알림 결정 | [기본 서비스](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchProviderCatalog.swift#L7)와 [외부 모듈을 연결한 서비스](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Providers/ExtendedProviderCatalog.swift#L7)를 노치와 [경고 판정기](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ThresholdNotifier.swift#L29)가 사용한다. | [조회 시작 조건](../../../rust/apps/desktop/src/engine/jobs.rs#L47), [서비스별 변환](../../../rust/crates/providers/src/lib.rs#L209), [한도 경고 규칙](../../../rust/crates/domain/src/limits.rs#L64), [macOS 전달](../../../rust/platform/macos/src/native/notifications.rs#L94)을 따로 검사할 수 있다. |
| CLI·위젯으로 내보내기 | [발행기](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Services/CompanionSnapshotPublisher.swift#L87)와 [공통 데이터 형식](../../../Sources/CodeRimShared/CompanionSnapshot.swift#L130)을 쓴다. [앱·CLI·Claude 도구](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Package.swift#L11)와 [위젯](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRimWidget/CodeRimWidget.swift#L191)이 Swift다. | [발행](../../../rust/apps/desktop/src/engine/jobs.rs#L358)·[CLI](../../../rust/apps/cli/src/main.rs#L172)·[Claude 도구](../../../rust/apps/claude-bridge/src/main.rs#L168)·[위젯 타임라인 계산](../../../rust/platform/apple-bridge/src/widget.rs#L222)은 Rust다. [WidgetKit 확장](../../../rust/apple/Widgets/WidgetExtension.swift#L7)과 [로그인 항목·Sparkle·위젯 새로고침](../../../rust/apple/Mac/HostServices.swift#L223)은 Swift다. |

[공유 라이브러리 9개](../../../rust/Cargo.toml#L12)는 계산 규칙, 입력 해석, 저장, 이전, 서비스 조회, 실행 상태, 공통 데이터 형식, 화면 모델, 모바일 공유를 맡는다. [데스크톱 앱](../../../rust/apps/desktop/Cargo.toml#L8)이 이들을 연결하고 운영체제에 따라 화면 구현을 선택한다. 따라서 공통 계산 검사가 통과해도 메뉴 항목, 스크롤 위치, 배너 전달과 같은 macOS 동작은 별도 확인이 필요하다.

## 개선 제안 6건

| 초기 제안 | 지금 동작 | 실제 사용 시 남는 차이 |
|---|---|---|
| I1 표시와 알림 분리 | 노치를 숨겨도 한도와 작업 알림을 별도로 켤 수 있다. [감시 조건](../evidence/M4.md) | 신규 설치에서는 두 알림이 모두 꺼져 있다. [숨김 상태 이전](../../../rust/crates/runtime/src/legacy.rs#L160) 때도 두 알림을 끈다. 노치를 다시 보여도 알림은 따로 확인해야 한다. |
| I2 출처와 시각 | 기기 사용량과 계정 합계, 측정과 내보내기를 구분한다. [표시 범위](workflows.md#계정과-한도) | [유휴 시 재수집](verification.md#2-최근-활동과-최근-수집)에서는 성공한 검사와 마지막 토큰 발생을 구분하기 어렵다. 오래된 측정 시각은 유지하면서 최근 검사 결과를 함께 표시할 필요가 있다. |
| I3 실패별 복구 | 서비스 상세의 [다음 단계](../../../rust/apps/desktop/src/engine/view.rs#L745)가 로그인·권한·요청 제한·유료 승인·Claude 첫 응답 대기를 구분한다. | [요청 제한 안내](../../../rust/apps/desktop/src/engine/view.rs#L310)는 잠시 뒤 재시도하라고 한다. 최초 제안의 구체적인 다음 재시도 시각까지 이 문구에서 알 수는 없다. |
| I4 사용 속도 | [이전 속도 문구](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/UsagePace.swift#L3)에서 [경과율·사용률·%p 차이](../../../rust/apps/desktop/src/engine/view.rs#L1033)로 바뀌었다. | 시간 40% 경과, 60% 사용이면 균등 사용보다 20%p 빠르다. 잔여량은 40%다. 이 비교에는 신뢰할 수 있는 한도 기간과 초기화 시각이 필요하다. |
| I5 전환 전 확인 | 현재와 대상 계정·워크스페이스·진행 중 작업·적용 범위를 확인한다. [전환 비교](workflows.md#계정과-한도) | [시험판 정책](../../../docs/ko/rust-preview.md)은 감시 대상과 새 CLI로 범위를 좁혔다. 기존 Codex 앱이나 기본 로그인을 전환하던 기능까지 축소할 것을 요구한 제안은 아니었다. |
| I6 분석 범위 정리 | 7일·30일·전체와 세부 검색, 기간과 전체 세션의 이미지 수를 구분한다. [분석 비교](workflows.md#사용량과-분석) | 기기 토큰은 여러 프로필을 포함할 수 있고 도구 활동은 현재 프로필 기준이다. [시간별·누적·비용 차트](screens.md)는 별도의 복원 후보다. 이번 비교는 macOS에 한정했다. |

## 제거 또는 통합 제안 4건

| 초기 제안 | 구현 결과 | 사용자에게 남는 차이 |
|---|---|---|
| R1 한꺼번에 울리는 경고 제거 | [실제 판정 비교](verification.md#5-cli와-알림)에서 사용률 79 → 100%는 100%만 한 번 요청했다. | 79 → 81 → 100%처럼 두 번으로 나눠 넘을 때는 두 단계 모두 요청한다. 80% 경고 자체는 남아 있다. |
| R2 Ollama Cloud 설정 이동 | [환경 변수와 저장 키](providers.md#111-codex부터-ollama-local까지)를 지원하며 제공업체 설정에 입력을 모았다. | 노치 설정에 있던 전용 입력과 그 자리에서 새 설정으로 바로 가는 링크는 찾지 못했다. 기존 설치의 키가 시험판에 자동으로 이어지는지는 검증하지 않았다. |
| R3 구형 독립 팝오버 제외 | 원본 [메뉴](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/StatusItemController.swift)에서 [설정의 사용량 화면](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsView.swift)으로 가던 방식은 유지했다. | 원본에도 별도 팝오버를 여는 일반 진입점이 없었다. 실제로 사라진 사용량 차트와 단축키는 따로 분류했다. |
| R4 위젯 선택 통합 검토 | [기존 복원 시험](../evidence/M7.md)에서 한 ID를 빼자 선택 4개 중 3개만 복원됐다. 계획의 보류 조건에 따라 네 종류를 유지했다. | [종류 ID는 같고 확장 번들 ID는 다르다.](verification.md#위젯-종류와-확장-번들) 사용자가 이미 배치한 위젯의 자동 승계는 실제 설치로 확인해야 한다. |

## 추가 제안 5건

| 초기 제안 | 지금 가능한 일 | 제한 |
|---|---|---|
| F1 이전 미리보기 | [합성 v18 DB 두 개](verification.md#합성-v18-데이터베이스)에서 원본 보존과 합계 일치를 확인했다. | [시험판에 기록을 먼저 만든 경우](verification.md#기록이-있는-시험판에서-이전을-찾는-경우) 이전 항목이 사라진다. 가져온 서비스는 감시 재개와 일부 재연결이 필요하다. |
| F2 화면 공유 모드 | [설정 사이드바](../../../rust/platform/macos/src/native/settings.rs#L879)나 [일반 설정](../../../rust/apps/desktop/src/engine/view.rs#L502)에서 이름과 제목을 가린다. | 초안에 있던 원클릭 전환은 [메뉴 막대](../../../rust/platform/macos/src/native/menu.rs#L104)에 없다. 위젯·CLI나 이미 전달한 알림까지 일괄 가리는 기능으로 보면 안 된다. |
| F3 한도 회복 통지 | [알림 비교](workflows.md#작업과-알림)의 조건에서 100% 소진 후 신청하고 새 측정으로 회복이 확인되면 한 번 알린다. | Codex·Claude·Zed·LiteLLM·Notion AI·IBM Bob에서 조건부 제공한다. LiteLLM 개별 키 예산은 제외한다. |
| F4 직전 기간 비교 | [사용량 비교](workflows.md#사용량과-분석)에서 직전 기간의 현지 같은 시각까지 비교한다. | 전체 기간과 임의로 선택한 구간에는 같은 비교가 적용되지 않는다. 비용은 실제 청구액과 다를 수 있다. |
| F5 로컬 진단 | [진단 명령](../../../rust/apps/cli/src/doctor.rs#L16)이 공유 파일의 호환 여부·활성 수·마지막 측정·권장 조치를 출력한다. | 시험판 명령은 `coderim-preview doctor`다. 이 검사만으로 외부 계정의 연결 성공을 판정할 수 없다. |

**교체 판단**　단계별 검증 대장은 합의한 범위의 구현과 시험 결과를 담는다. 이전 사용자에게 필요한 동작은 [실제로 재현한 네 문제](README.md#먼저-고칠-네-가지)부터 해결하고, 계정 전환 범위와 노치·차트 복원 여부를 별도로 결정해야 한다.
