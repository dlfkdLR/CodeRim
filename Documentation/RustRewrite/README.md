# CodeRim Rust 재작성과 검증 결과

**macOS R0–R8**　[구현과 검증 결과](macOS-port-plan/results/README.md) · [화면 67쌍](macOS-port-plan/results/ui/index.html) · [동작 113개](macOS-port-plan/results/workflows.md) · [원래 계획](macOS-port-plan/README.md) · [세 에이전트의 재비교](macOS-recheck/README.md) · [원격 분기 검토](migration-full-rust-review/README.md)

**macOS 후속 복원**　[검증 결과와 남은 차이](macOS-restoration/results.md) · [Swift와 비교](macOS-restoration/reference/README.md) · [동작 113개](macOS-restoration/outcomes.md) · [서비스 70개](macOS-restoration/provider-results.md)

**[인수 보고서](evidence/Final.md) · [지속 모드 실행 지침](execution.md) · [진행 현황과 다음 작업](status.md) · [단계별 완료 조건](acceptance.md) · [검증 대장](coverage.md) · [최종 완료 판정](acceptance.md#final)**

**2.1.41-rust.1 · 구현 45/45, 환경 검증 1/13.** 로컬 시험판을 만들었으며 [남은 환경 검사](evidence/Final.md#remaining) 12개를 확인한 뒤에 출시 여부를 판정한다.

M0부터 M9까지의 구현은 [Rust 작업 공간](../../rust/README.md)에 있다. [한국어 시험판 안내](../../docs/ko/rust-preview.md)에서 설치·기록 이전·복구를 확인할 수 있다. 재개할 때는 진행 현황에서 마지막 통합 결과와 다음 작업을 먼저 확인한다. 구현 45개와 환경 검증 13개의 통과 근거를 대조해 최종 판정 A와 B를 모두 충족할 때 전체 재작성 완료로 기록한다. 운영 배포는 별도 요청에 따른다.

**기준**  `rust-rewrite` 분기점 `6ae4bb71` · [macOS 2.1.41](../../Config/Release.env) · [Windows 2.1.41](../../Windows/Release.env)

**[실행 계획과 첫 작업 8개](plan.md#first) · [Rust 목표 구조](rust-architecture.md) · [데이터 이전과 복구](rust-architecture.md#migration)**

추천 15건을 [실행 계획](plan.md#recommendations)에 반영했다. 기존 기능 74개와 제공업체 70개는 모두 이식 범위에 넣었다. 초기 검토표의 결정 칸은 사용자가 선택을 기록할 수 있게 보존했다. 실제 구현과 환경별 검사는 [검증 대장](coverage.md)을 따른다. 기능은 사용자가 따로 선택하거나 변경할 수 있는 동작을 기준으로 묶었다. 제공업체는 그중 연결 기능에 속하는 별도 목록이므로 두 수를 합산하지 않는다.

| 작업 | 열어 볼 문서 | 기록할 내용 |
|---|---|---|
| 구현을 시작하거나 재개한다 | [실행 지침](execution.md) · [진행 현황](status.md) | 에이전트별 담당 파일, 마지막 통합 결과, 다음 행동 |
| 구현 순서와 범위를 정한다 | [단계별 실행 계획](plan.md) | M0–M9 결과물, 기능·서비스별 이식 순서 |
| 완료 여부를 판정한다 | [완료 조건](acceptance.md) · [검증 대장](coverage.md) | 구현·환경별 증거, 실패와 대기 사유, 최종 판정 |
| 구현 경계를 확인한다 | [목표 구조와 데이터 이전](rust-architecture.md) | Cargo 작업 공간, 플랫폼 경계, 상태·복구 규칙 |
| 추천안을 검토한다 | [개선·제거·추가 제안](recommendations.md) | 제안별 이유, 우선순위, 완료 조건을 비교한다. |
| 기존 기능을 고른다 | [기능 검토표](features.md) | 각 ID의 결정과 변경할 동작 |
| 지원할 서비스를 정한다 | [제공업체 검토표](providers.md) | 서비스별 결정과 유지할 로그인 경로 |
| 변경 영향을 확인한다 | [구조와 데이터 흐름](architecture.md) | 영향받는 화면, 저장 데이터, 외부 인터페이스와 테스트 |
| 새 기능을 제안한다 | [신규 제안](#new) | 해결할 문제, 대상, 완료 조건 |

### 기능별 바로가기

| 영역 | ID | 항목 | 검토할 차이 |
|---|---|---:|---|
| [시작과 설정](features.md#shell) | UI01–UI07 | 7 | 메뉴 막대·트레이, 로그인 시 실행, 갱신 방식 |
| [노치와 알림](features.md#notch) | N01–N09 | 9 | 표시 방식, 위치, 링, 임계치, 완료 알림 |
| [작업과 세션](features.md#activity) | S01–S07 | 7 | 실시간 활동, 세션 계층, 대화 이동과 원격 목록 |
| [서비스 연결과 한도](features.md#providers) | P01–P09 | 9 | 공통 연결 과정과 개별 서비스의 측정 단위 |
| [계정](features.md#accounts) | A01–A05 | 5 | 계정 보관, 수동 전환, 원격 이력 동의 |
| [토큰 분석과 기록](features.md#usage) | U01–U15 | 15 | 수집, 차트, 세션 검색, 비용, 재집계와 삭제 |
| [CLI와 위젯](features.md#companions) | C01–C05, W01–W05 | 10 | 두 CLI의 호환 범위, Mac 전용 위젯 4종 |
| [iPhone과 릴레이](features.md#mobile) | M01–M06 | 6 | 기기별 공유, 백그라운드 푸시, 서버 보관 |
| [진단·배포·웹](features.md#ops) | D01–D06 | 6 | 설치 이전, 업데이트, 사이트와 문서 유지 |

## 범위를 정할 때 함께 볼 항목

| 검토할 선택 | 연결된 기능 | 결정할 때 확인할 점 |
|---|---|---|
| 노치를 단순화하거나 없앤다 | N01–N09, S01–S06, P08, C02 | 현재 Mac에서 한도 조회와 캐시를 노치 관련 코드가 맡는다. 노치를 숨겨도 CLI와 위젯은 마지막 측정값을 읽는다. 알림과 계정 진입점을 어디에 둘지도 정한다. |
| Codex·Claude 이외의 서비스를 줄인다 | P01–P09, C02, W05, M03, D05 | 실제 연결 경로, 사용자가 저장한 ID, 과거 위젯·CLI 선택값을 어떻게 처리할지 정한다. OpenCode Go는 Mac 활동 감시도 연결되어 있다. |
| 저장 계정 전환을 제외한다 | A01–A04, P05–P06, A05 | 현재 로그인으로 한도를 읽는 기능, 계정 이력, 저장된 복사본 정리를 따로 결정한다. |
| 로컬 이력과 분석을 줄인다 | U01–U15, S04, C02, W02, M02 | 화면만 줄일지 수집도 중단할지 구분한다. DB를 바꾸면 사용자가 이미 지운 기록의 재유입 여부를 확인한다. |
| iPhone 공유를 변경한다 | M01–M06, D01 | 데스크톱 송신, iPhone 앱, 릴레이, APNs를 구분한다. 기존 기기 해제와 서버 사본 삭제 경로도 검토한다. |

위 표는 범위를 바꾸는 경우의 영향 예시다. 현재 계획은 노치, 계정, 로컬 기록, iPhone 연동과 70개 서비스의 지원을 유지하는 방향이다.

<a id="new"></a>
## 신규 제안

기존 동작 개선은 해당 기능의 메모에 적고, 기존 표에 없는 기능은 이곳에 추가한다. 예를 들어 완료 조건에는 사용자가 어디에서 무엇을 했을 때 어떤 결과를 확인할 수 있는지 적는다.

| 제안 ID | 해결할 문제와 새 동작 | 대상 플랫폼 | 관련 기능 ID | 완료 조건 | 우선순위 | 결정 |
|---|---|---|---|---|---|---|
| F1 | 기존 데이터 이전 미리보기 | Mac·Win | D04, U15 | 원본 무변경과 복구 확인 | M3·8 | [구현 통과](evidence/M3.md) |
| F2 | 이름 가리기 제거 | Mac·Win | N09, S05, A01 | 기존 설정을 무시하고 계정·프로젝트·세션 이름 표시 | M5 | [전환 검사](../../rust/apps/desktop/src/engine/tests.rs) · [이전 구현](evidence/M5.md) |
| F3 | 한도 회복 시 한 번 알림 | Mac·Win | N08, P08 | 같은 계정의 새 측정으로 회복 확인 | M9 | [구현 통과](evidence/M9.md) |
| F4 | 직전 기간과 비교 | Mac·Win | U03, U05, U06 | 경과 시각 일치와 누락 표시 | M9 | [구현 통과](evidence/M9.md) |
| F5 | 로컬 CLI 진단 | Mac·Win | C02, D01 | 네트워크·계정 조회 없이 진단 | M9 | [구현 통과](evidence/M9.md) |
| NEW01 | | | | | | — |
| NEW02 | | | | | | — |
| NEW03 | | | | | | — |

## 구조와 호환성 검토 기록

다음 표는 시험판에서 선택한 구조와 호환 범위다.

| 항목 | 시험판 구현 | 근거와 검증 |
|---|---|---|
| 플랫폼 | 두 데스크톱, CLI, 위젯·iPhone·릴레이·웹을 구현했다. | [실행 환경별 결과](evidence/Final.md) |
| 데이터 | 기존 DB 복사본을 새 서비스별 SQLite로 변환한다. | [삭제 기준·제외 ID·롤백](rust-architecture.md#migration) |
| 계정·설정 | 지원하는 표시 설정을 옮긴다. 계정은 시험판에서 다시 연결한다. | [이전 안내](../../docs/ko/rust-preview.md) |
| 연동 | Mac·Win의 기존 JSON을 각각 지원한다. 위젯은 4종을 유지했다. | [모바일·릴레이 호환성](evidence/M7.md) |
| 설치 | 시험판을 별도 설치한다. 정식 업데이트는 기존 2.1.41을 유지한다. | [설치와 복구](evidence/M8.md) |
| 검증 | 합성 사례, 기존 앱과 결과 비교, 네이티브·실기기·배포 검사를 구별한다. | [판정 기준](acceptance.md#final) |

## 근거와 한계

- 기준 커밋의 소스, 설정, 테스트, 한영 문서를 대조했다. 운영 서비스 상태, 전체 제공업체 실계정 연결, Windows·iPhone 실기기 동작은 이번 조사에서 확인하지 않았다.
- [이전 구조 개편 계획](../REFACTOR_PLAN.ko.md)과 [Rust 정규화 실험](../../Experiments/Normalization/README.ko.md)은 과거의 부분 도입 검토다. 해당 실험은 현재 제품 빌드에 포함되지 않는다. 시험판에서 선택한 [플랫폼별 구현과 남은 경계](rust-architecture.md#platforms)를 확인할 수 있다.
- [제품 설명](../../PRODUCT.ko.md)에는 Windows 2.1.34와 iPhone 미출시 설명이 남아 있다. 버전은 각 플랫폼의 Release.env를 따랐다. [iPhone 전용 문서](../IPHONE.ko.md)는 내부 TestFlight를 언급한다. 실제 배포 여부는 별도 확인이 필요하다.
- [시작 안내](../../docs/ko/getting-started.md)와 Mac 소스의 작업 시간·토큰 설정 설명이 다르다. S05는 [Mac 설정](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/NotchSettingsView.swift), [세션 행](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/TooltipCard.swift), [Win 설정](../../Windows/src/CodeRim.Windows/Views/DashboardWindow.cs)에 직접 연결된 동작을 기준으로 한다.
- [기존 Windows 안내](../WINDOWS.ko.md)의 활동 범위 설명과 달리 [Mac 등록 코드](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift)에는 [OpenCode 감시기](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/OpenCodeActivityMonitor.swift)도 있다. 상세 로컬 토큰 집계는 두 플랫폼 모두 Codex·Claude에 한정된다.
