# 현재 구조와 변경 영향

[검토 안내](README.md) · [기능 검토표](features.md) · [제공업체 검토표](providers.md)

`6ae4bb71`의 제품 코드를 기준으로 작성했다. 아래 그림은 데이터의 이동을 나타낸다. 같은 화살표를 따라가도 Mac과 Windows는 별도의 구현을 실행한다.

## 1. 어떤 숫자가 어디에서 오는가

```mermaid
flowchart LR
  Logs["Codex·Claude JSONL"] --> Parse["증분 읽기·정규화"] --> DB[("기기별 SQLite")]
  DB --> Local["로컬 합계·분석"]
  Prices["번들 가격표"] --> Local
  Services["app-server·Claude 상태 줄·서비스별 어댑터"] --> Limits["계정 한도·크레딧·상태"]
  Profile["선택한 ChatGPT 계정 이력"] --> History["Overview의 계정 이력"]
  Activity["세션·프로세스·로컬 색인"] --> Tasks["활동 상태"]
  Local --> UI["데스크톱 화면"]
  Limits --> UI
  History --> UI
  Tasks --> UI
  Local --> Snapshot["연동 스냅샷"]
  Limits --> Snapshot
  Snapshot --> CLI["CLI"]
  Snapshot --> Widget["Mac 위젯"]
  Snapshot --> Mobile["기기별 공유 데이터"]
  Tasks --> Mobile
  Mobile --> Relay["선택적 릴레이"] --> Phone["iPhone·Live Activity"]
```

| 값 | 범위와 수명 | 함께 봐야 하는 기능 |
|---|---|---|
| 로컬 토큰 | 이 기기에서 읽은 기록을 서비스별로 보관한다. 계정이 바뀌어도 유지한다. | U01–U08, S04, C02, W02 |
| 계정·서비스 한도 | 계정과 측정 시각에 묶인다. 갱신 실패 시 상태에 따라 마지막 값을 표시하거나 무효화한다. | P05–P09, N04, N08, A04 |
| ChatGPT 프로필 합계 | 동의한 현재 계정의 서버 집계다. 로컬 DB, CLI, 위젯 합계에 더하지 않는다. | A05, U02 |
| API 환산 비용 | 가격을 아는 사용량에 요율을 적용한다. 단가 누락과 실제 비용 0을 구분한다. | U10, C04, W02–W03 |
| 활동 상태 | 작업 진행·대기·종료의 근거다. 활동 목록만으로 토큰 이벤트를 만들지 않는다. | S01–S07, N09, M02–M04 |

## 2. 실행 단위와 의존성

| 실행 단위 | 진입점과 소유 관계 |
|---|---|
| macOS 14+ | [Package.swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Package.swift)의 SwiftUI·AppKit 앱. [CodeRimApp](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/CodeRimApp.swift)이 Codex·Claude용 UsageStore, 프로필, 한도, Claude 연동을 생성한다. [SettingsEnvironment](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsEnvironment.swift)가 설정 화면에 전달한다. |
| Mac 창과 노치 | [StatusItemController](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/StatusItemController.swift)가 메뉴를 만들고 [SettingsWindowController](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsWindowController.swift)가 설정을 연다. [NotchController](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift)는 제공업체·감시기·창을 연결한다. [NotchWindowController](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift)는 위치와 입력을 담당한다. |
| Mac 도우미 | [ClaudeBridge](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRimClaudeBridge/main.swift)는 상태 줄 입력을 [ClaudeBridgeCore](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Sources/ClaudeBridgeCore)로 처리한다. [CLI](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Sources/CodeRimCLI)와 [WidgetKit](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Sources/CodeRimWidget)은 [CodeRimShared](../../Sources/CodeRimShared/)의 모델을 읽는다. 위젯 확장은 [별도 Xcode 프로젝트](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/WidgetExtension)로 빌드한다. |
| Windows 11 | [.NET 10 솔루션](../../Windows/CodeRim.Windows.sln)의 WPF [App](../../Windows/src/CodeRim.Windows/App.xaml.cs)이 트레이와 창을 구동한다. [DashboardStore](../../Windows/src/CodeRim.Windows/ViewModels/DashboardStore.cs)가 로컬 기록, 계정, 활동, 한도, 모바일 상태를 조율한다. [Views](../../Windows/src/CodeRim.Windows/Views/)는 화면을 구성한다. |
| Windows 도우미 | [CodeRim.CLI](../../Windows/src/CodeRim.CLI/)는 조회와 Claude 연결을 담당한다. [UpdateWorker](../../Windows/src/CodeRim.UpdateWorker/)가 업데이트 작업을 분리한다. 둘 다 [Core](../../Windows/src/CodeRim.Core/)의 서비스와 모델을 활용한다. |
| iOS 17.2+ | [앱](../../iOS/CodeRimMobile/CodeRimMobileApp.swift)과 [Live Activity 확장](../../iOS/CodeRimLiveActivity/)이 별도 타깃이다. [MobileAppModel](../../iOS/CodeRimMobile/MobileAppModel.swift)은 연결과 표시 상태, [MobileEnrollment](../../iOS/CodeRimMobile/MobileEnrollment.swift)는 등록과 복구를 담당한다. |
| 릴레이 | [Worker](../../MobileRelay/src/worker.mjs)와 [Pages 진입점](../../MobileRelay/pages/)이 있다. [relay.mjs](../../MobileRelay/src/relay.mjs)가 연결·스냅샷·푸시를 조율한다. SQLite 기반 Durable Object를 사용한다. |
| 웹사이트 | [website](../../website/)의 정적 HTML·CSS·JS. [sync-providers.py](../../website/scripts/sync-providers.py)가 문서와 공유 이름에서 웹 목록을 만든다. 앱 로그인·로컬 DB와 연결되지 않는다. |

## 3. 수집부터 화면까지

### 로컬 기록 U01–U15

1. **탐색**  [Mac 원본 선택](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Domain/UsageProvider.swift)은 Codex의 `~/.codex/sessions`와 `archived_sessions`, Claude의 `projects`를 고른다. Claude는 절대 경로인 `CLAUDE_CONFIG_DIR`을 지원한다. [Win 탐색](../../Windows/src/CodeRim.Core/Services/UsageSourceDiscovery.cs)은 Codex의 `CODEX_HOME`도 지원한다. 파일 변경 알림은 재검사 신호다.
2. **읽기**  [Mac 수집기](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Sources/CodexUsageCollector.swift)는 두 서비스에 공통으로 쓰인다. [SourceIntegrityReader](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Sources/SourceIntegrityReader.swift)가 읽기 범위와 파일 연속성을 검사한다. 기본 한 번에 128 MiB, 소스별 파싱 16 MiB, 작업 시간 목표 5초다. 남은 기록은 다음 회차로 넘긴다. [Win 스캐너](../../Windows/src/CodeRim.Core/Services/UsageScanner.cs)는 파일 읽기와 캐시를 조정한다.
3. **해석**  [Swift UsageCore](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Sources/CodeRimUsageCore)와 [C# UsageCore](../../Windows/src/CodeRim.UsageCore/)에 파서, 정규화, 기간 계산이 각각 있다. Mac은 [SourceImportSession](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Sources/SourceImportSession.swift), Win은 [UsageLogSession](../../Windows/src/CodeRim.UsageCore/Parsing/UsageLogSession.cs)이 행 단위 상태를 관리한다.
4. **저장**  Mac은 [SQLiteDatabase](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Persistence/SQLiteDatabase.swift)에서 이벤트, 세션 카운터, 체크포인트와 부분 집계 근거를 트랜잭션으로 갱신한다. Win은 [UsageRepository](../../Windows/src/CodeRim.Core/Services/UsageRepository.cs)에서 제공업체와 이벤트 ID로 병합한다. 재실행·중복 로그·파일 교체·삭제 후 재탐색은 서로 다른 사례다.
5. **표시**  [UsageStore](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/UsageStore.swift)는 캐시를 먼저 읽고 새로고침 요청을 합친다. 버전과 요청 ID로 오래된 분석 결과를 버린다. [UsageAnalyticsPresentation](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageAnalyticsPresentation.swift)과 [Win 분석 상태](../../Windows/src/CodeRim.Windows/ViewModels/DashboardStore.Analytics.cs)가 선택 구간과 화면용 데이터를 관리한다.

**집계 예시**  입력 1,000개 중 캐시 입력 400개, 출력 200개라면 전체는 1,200개다. 차트는 비캐시 입력 600개, 캐시 입력 400개, 출력 200개로 나눈다. 같은 스냅샷을 다시 읽어도 합계는 그대로다.

- [Codex 정규화](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRimUsageCore/UsageNormalizer.swift)는 누적값의 증가분을 쓴다. 최초 기준 불명, 역순, 카운터 재시작, 모순된 캐시 값을 구분한다.
- [Claude](../CLAUDE.ko.md)는 비캐시 입력·캐시 읽기·캐시 생성을 입력에 포함한다. 같은 메시지의 스트리밍 갱신은 성분별 최대값과 소유 관계를 반영한다.
- [기간 계산](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRimUsageCore/UsagePeriodBounds.swift)은 현지 달력, 주 시작일, 시간대 변화를 반영한다. 전체 누계와 선택한 차트 구간은 구분한다.
- 양쪽 파서는 일부 잘못된 입력에 다르게 반응한다. 예를 들어 잘못된 Codex 캐시 쓰기 값은 Swift에서 거부하고 Windows에서는 미상으로 처리한다. [차이 목록](../REFACTOR_PLAN.ko.md)을 참고한다.

### 한도·계정·활동 P01–P09, A01–A05, S01–S07

| 경로 | 구현과 동작 |
|---|---|
| Codex | [AppServerLimitProvider](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Limits/AppServerLimitProvider.swift) → [AccountLimitStore](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Limits/AccountLimitStore.swift). 읽기 전용 한도 요청과 [ChatGPT 프로필](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Profile/ProfileUsageStore.swift)은 독립적이다. |
| Claude | [ClaudeIntegrationStore](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Services/ClaudeIntegrationStore.swift)와 [CLI 서비스](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Services/ClaudeCLIService.swift)가 설치·로그인 상태를 확인한다. 상태 줄의 `rate_limits`가 없어도 별도 프로젝트 로그는 토큰 출처가 될 수 있다. |
| 서비스 연동 | Mac의 [NotchUsageStore](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchUsageStore.swift)가 선택 서비스별 조회와 실패 후 재시도 간격을 관리한다. [확장 등록](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Providers/ExtendedProviderCatalog.swift)은 고정된 CodexBarCore에 의존한다. Win은 [ProviderConnections](../../Windows/src/CodeRim.Windows/Services/ProviderConnections.cs), [기본 구현과 JS 실행기](../../Windows/src/CodeRim.Core/Providers/)를 사용한다. |
| 저장 계정 | [Mac Accounts](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Sources/CodeRim/Accounts)와 [Win 계정 처리](../../Windows/src/CodeRim.Windows/ViewModels/DashboardStore.NativeAccounts.cs)가 담당한다. Mac의 Codex 등록·전환은 지원 데스크톱과 기본 홈의 파일 기반 로그인이 필요하다. 교체 뒤 확인에 실패하면 동시 변경을 덮어쓰지 않고 미검증 상태를 표시한다. [전환 절차](../ACCOUNTS.ko.md) |
| 활동 | Mac 노치는 Codex, Claude, OpenCode Go를 감시한다. [SessionTokenReader](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/SessionTokenReader.swift)가 로컬 DB에서 상위 대화별 토큰을 읽는다. 노치를 숨기면 노치용 감시기가 멈추지만 한도 조회는 계속된다. Mac의 모바일용 감시기는 Codex·Claude 두 개를 따로 실행한다. |

<a id="storage"></a>
## 4. 저장 위치와 외부 인터페이스

| 경계 | 현재 형식 | 이전·제거 시 확인할 것 |
|---|---|---|
| Mac 앱 식별자 | [AppPaths](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/AppPaths.swift)는 `dev.codexmeter.CodexMeter`에 `~/Library/Application Support/CodexMeter`를 쓴다. 그 외 호스트는 `CodexMeter-Development`를 쓴다. | 이름 변경 이력, 실제 번들 ID, 기존 사용자 폴더와 개발 데이터의 분리 |
| Mac 사용량 DB | `CodexMeter.sqlite`, `Claude.sqlite`, [스키마 18](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Persistence/SQLiteSchema.swift). `usage_events`, `parsing_state`, `session_counters`, `session_metadata`, `app_metadata`, `partial_evidence` 등 | 이벤트 ID, 프로젝트 키, 읽은 위치, 삭제 기준 시각, 부분 집계 상태, 재개방 시 중복 여부 |
| Windows 데이터 | [기본 폴더](../../Windows/src/CodeRim.Core/Services/CompanionFile.cs)는 `%LOCALAPPDATA%\CodeRim`. `usage.sqlite` 스키마 2에서 제공업체를 구분한다. `settings.json`, `project-key.bin`, `claude-limits.json`도 있다. | Mac DB와 테이블 구성이 다르다. 더 최신인 Windows 스키마는 쓰기를 막는다. |
| 설정과 인증 | Mac은 UserDefaults, [마지막 측정값](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/UsageArchive.swift), Keychain을 구분한다. Win은 [CredentialVault](../../Windows/src/CodeRim.Windows/Services/CredentialVault.cs)와 사용자별 DPAPI를 사용한다. | 모니터링 해제, 계정 복사본 삭제, 도구 로그아웃, Claude 설정 원복의 차이 |
| Mac CLI·위젯 | [Publisher](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Services/CompanionSnapshotPublisher.swift) → [스키마 1](../../Sources/CodeRimShared/CompanionSnapshot.swift). CLI 파일은 `CodexMeter/Companion/snapshot.json`. [위젯 경로](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRimShared/CompanionSnapshotFile.swift)는 빌드 설정에 따라 로컬 파일 또는 App Group이다. | `schemaVersion`, `generatedAt`, `providers`, ID, 기간, 단위, 원본 측정 시각, 만료, 위젯 종류별 ID, CLI 종료 코드 |
| Win CLI | [CompanionFile](../../Windows/src/CodeRim.Core/Services/CompanionFile.cs)의 `snapshot.json`도 버전 1이다. 명령과 필드는 독립 정의다. | OS별 JSON 샘플을 각각 비교한다. Windows의 Claude 상태 줄·세션 등록 명령도 확인한다. |
| 모바일 | [MobileConnectionStore](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Services/MobileConnectionStore.swift)가 [모바일 전용 모델](../../Sources/CodeRimShared/MobileModels.swift)로 변환한다. Mac은 제공업체별 최대 두 한도 구간, 오늘 토큰, 최대 64개 활동을 선별한다. | 페어링 호환성, 기기 식별, 연결 해제, 제목 공유 기본 꺼짐, 마지막 서버 사본의 삭제 범위 |

로컬 사용량 DB에는 숫자, 모델, 프로젝트 식별자·폴더명, 세션 관계를 보관한다. 대화 원문, 전체 경로, 첨부 바이트, 계정 자격 증명은 제외한다. 화면에 보이는 제목은 로컬 색인 등과 결합할 수 있다. 모바일 제목 공유는 별도의 선택이다. [개인정보 경계](../PRIVACY.ko.md)

## 5. 배포와 운영 의존성

- **Mac**  [의존성 준비](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Scripts/prepare_swift_dependencies.py)가 고정된 CodexBar에 검토된 패치를 적용한다. [빌드 스크립트](../../Scripts/build_release.sh)가 arm64·x86_64 앱, CLI, Claude 도우미, 위젯, Sparkle과 리소스를 묶는다. 로컬 서명과 배포용 서명·공증은 별도 단계다.
- **Windows**  [Installer](../../Windows/Installer/), [패키징 스크립트](../../Windows/Scripts/), [업데이트 실행기](../../Windows/src/CodeRim.Core/Services/WindowsUpdateWorker.cs)가 아키텍처별 설치·검증·재시작·복구를 나눠 맡는다. 설치 파일 게시자 서명과 업데이트 검증은 별개다.
- **모바일**  [API](../../MobileRelay/src/relay.mjs)는 `/v1/pairing/*`, `/v1/snapshot`, `/v1/view`, `/v1/activities` 등을 처리한다. [저장](../../MobileRelay/src/store.mjs), [요청 예산](../../MobileRelay/src/budget.mjs), [예약 작업](../../MobileRelay/src/alarms.mjs), [APNs](../../MobileRelay/src/apns.mjs)가 분리되어 있다. 자동 시작은 푸시 설정과 기기 권한이 필요하다.
- **제품 외부**  [사용자 안내](../../docs/ko/README.md), [번역 목록](../../docs/translations.json), [가격표](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Sources/CodeRim/Pricing), [로고](../PROVIDER_LOGOS.ko.md), [NOTICE](../../NOTICE)와 사이트 예시도 기능 변경의 영향을 받는다.

<a id="checks"></a>
## 6. 기존 동작을 확인할 테스트

| 변경 영역 | 비교할 입력과 기대 결과 | 근거 |
|---|---|---|
| U01–U04 | 반복·역순·초기 기준 미상·카운터 재시작, 윤일·DST·주 경계에서 중복과 누락 확인 | [파서](../../Tests/Fixtures/codex-token-parser-v1.json) · [정규화](../../Tests/Fixtures/usage-normalization-v1.json) · [기간](../../Tests/Fixtures/usage-periods-v1.json) |
| U01, U14–U15 | Claude 복사·스트리밍·부모 관계, DB 재개방, 삭제 이후 재탐색 | [Claude](../../Tests/Fixtures/claude-usage-v1.json) · [DB](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Tests/CodeRimTests/PersistenceTests) · [대용량 기록](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Tests/CodeRimTests/PerformanceTests) |
| P01–P09, A01–A05 | 일시 실패와 인증 만료, 계정 전환 중 오래된 응답 거부, 동시 변경 | [갱신](../../Tests/Fixtures/provider-refresh-v1.json) · [제공업체별 검사](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/Providers/ProviderMatrixTests.swift) · [Codex](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/CodexAccountSwitchingTests.swift) · [Claude](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/ClaudeAccountSwitchingTests.swift) |
| UI, N, S, U | 숨김·펼침, 세션 계층, 좁은 창·큰 창, 라이트·다크, 실제 텍스트와 OCR 차이 | [노치](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Tests/CodeRimTests/Notch) · [설정](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/SettingsLayoutTests.swift) · [분석](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/AnalyticsMetricLayoutTests.swift) |
| C, W | 스냅샷 시각·만료·선택값, JSON, watch, 종료 코드, 위젯 표시 | [공유 테스트](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Tests/CodeRimCompanionTests) · [Mac CLI](../../Tests/Scripts/companion_cli_tests.py) · [Win CLI](../../Windows/tests/cli_regression_tests.py) |
| M | 일회용 페어링·취소, 연결 해제, 푸시와 혼잡 시 동작 | [공통 입력](../../Tests/Fixtures/mobile-pairing-v1.txt) · [iOS](../../iOS/CodeRimMobileTests/) · [UI](../../iOS/CodeRimMobileUITests/) · [릴레이](../../MobileRelay/test/) |
| D | 패키지 구성·아키텍처, 업데이트, 복구, 설치 이전과 문서 링크 | [Apple CI](../../.github/workflows/ci.yml) · [Windows CI](../../.github/workflows/windows.yml) · [사이트 검사](../../website/scripts/) · [문서 검사](../../Scripts/validate_docs.py) |

공통 입력은 [Swift 코어 테스트](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Tests/CodeRimUsageCoreTests), [Windows 코어 테스트](../../Windows/tests/CodeRim.UsageCore.Tests/), [Windows 통합 테스트](../../Windows/tests/CodeRim.Core.Tests/) 등에서 나눠 사용한다. 기기·계정·배포 환경에 의존하는 결과는 합성 입력만으로 확정할 수 없다.
