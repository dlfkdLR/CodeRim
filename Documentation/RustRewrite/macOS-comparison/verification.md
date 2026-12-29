# 비교 방법과 재현 기록

[핵심 결론](README.md) · [동작 대조표](workflows.md) · [일곱 쌍의 화면](screens.md) · [수치 원본](samples.json)

2026-12-28 UTC에 Apple M5(arm64), macOS 27.3.1, Xcode 27.3, Rust 1.100.1 환경에서 대조했다. 날짜가 12월 29일인 캡처는 한국 시간이다. 모든 입력은 시험용 계정 상태·임시 파일·합성 세션이다. 데스크톱의 일반 실행과 실제 계정 조회는 하지 않았다.

## 무엇을 비교했나

| 범위 | Swift | Rust |
|---|---|---|
| 기준 | `6ae4bb7132a7d5af9088530f8f62c4edcefa0f2b`의 2.1.41 | 같은 작업 트리의 `2.1.41-rust.1`. Rust 파일은 위 커밋에 포함되지 않는다. |
| Mac 번들 | CodeRim, 빌드 20141, `dev.codexmeter.CodexMeter` | CodeRim Preview, 빌드 20141.1, `dev.coderim.CodeRim.RustPreview` |
| 공통 | macOS 14 이상, 배포본 숫자 버전 2.1.41 | 동일. Preview 접미사는 프로젝트 버전이다. |
| 검사 | 앱·CLI의 arm64 및 x86_64 포함 여부, 번들 서명 구조 검사 통과 | 동일. 실제 Intel 실행·공증·배포 업데이트 검증은 별도다. |
| 업데이트 | 번들 안에 피드가 있고 자동 확인·설치가 켜져 있다. 간격은 86,400초다. | 검사한 번들에는 피드가 없고 자동 확인·설치가 꺼져 있다. 별도 피드 설정을 지원한다. |

- Swift의 `Sources`, `Tests/CodeRimTests`, `WidgetExtension`, 빌드 버전·패키지 설정이 위 커밋과 같음을 대조했다. Rust는 기존 빌드 명세에 있는 699개 입력 파일의 내용을 다시 확인했다. 명세의 집합 식별값은 `83adb8334492366eefc49dd21d941b7d885f1a4a05dd7e12909c4fdb0ec93008`이다.
- **컨텍스트 분리**에 새 에이전트 6개를 썼다. 둘은 상대 구현을 보지 않고 각각 한쪽의 실제 시작점과 화면 동작을 정리했다. 나머지 넷은 데이터, 서비스·계정, 노치·알림, Swift가 링크한 외부 모듈을 독립 검토했다. 최종 대조에서는 논점이 갈리거나 영향이 큰 조건을 골라 아래 실험으로 확인했다.
- 앱에 연결되지 않은 뷰 선언, 예시 데이터만 보여 주는 `--preview`, 테스트 전용 경로를 실제 사용자 기능으로 세지 않았다. 실험은 제품 구현과 시험용 입력이 만나는 지점을 아래에 구분했다. 판정은 이 버전과 시험 조건에 한정한다.

## 1. 긴 작업의 완료 이벤트

**결과**　직전 검사에서 진행 중이었던 작업이 중간 검사에서 사라지면 Rust가 뒤따르는 종료를 새 완료로 알리지 못했다. 최종 종료 자체는 읽는다. 이 차이는 OS 알림 권한보다 앞선 단계에서 발생한다.

동일 ID와 세션 메타데이터를 갖는 하나의 Codex JSONL에 `task_started`를 기록했다. 첫 검사 뒤 `function_call_output`을 추가하고, 다음 검사 뒤 `task_complete`를 추가했다. 시계를 4초씩 전진시켰으며 실제로 잠자기를 기다리는 방식은 쓰지 않았다. Swift에는 해당 파일을 가리키는 임시 스레드 인덱스, Rust에는 유효한 시험용 통계 DB를 제공했다. 새 디렉터리에서 각 판독기가 읽은 최종 파일의 해시가 일치하는지 검사했다.

| 출력 본문 크기 | 중간 검사 | Swift 세션 상태 | Rust 세션 상태 | 완료 이벤트 수 Swift / Rust |
|---|---|---|---|---:|
| 16 KiB 1개 | 있음 | 진행 → 진행 → 유휴 | 진행 → 진행 → 완료 | 1 / 1 |
| 500 KiB 1개 | 있음 | 진행 → 진행 → 유휴 | 진행 → 진행 → 완료 | 1 / 1 |
| 512 KiB 1개 | 있음 | 진행 → 진행 → 유휴 | 진행 → 사라짐 → 완료 | 1 / 0 |
| 640 KiB 1개 | 있음 | 진행 → 진행 → 유휴 | 진행 → 사라짐 → 완료 | 1 / 0 |
| 8 KiB 80개 | 있음 | 진행 → 진행 → 유휴 | 진행 → 사라짐 → 완료 | 1 / 0 |
| 위와 동일한 바이트 | 없음 | 진행 → 유휴 | 진행 → 완료 | 1 / 1 |

- 크기는 출력 본문 기준이다. 예를 들어 8 KiB 80개에 JSON 포장과 줄바꿈을 포함하면 664,480바이트다. 조건은 파일 전체 크기보다 **마지막 512 KiB에 온전한 작업 경계가 있는지**, 그리고 **종료 전 검사했는지**다.
- [Swift의 증분 판독](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/CodexTurnActivity.swift#L24)과 [완료 감지](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/SessionCompletionWatcher.swift#L29), Rust의 [끝부분 판독](../../../rust/crates/runtime/src/activity.rs#L150), [변경 후 캐시 대체](../../../rust/crates/runtime/src/activity.rs#L550), [다음 이벤트 판정](../../../rust/crates/runtime/src/activity.rs#L85)을 직접 사용했다. 원본에는 이미 [긴 작업 재현 테스트](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/Notch/CodexActivityTests.swift#L230)가 있다.
- 16 KiB 대조군의 마지막 행을 `turn_aborted`로 바꾸면 Swift는 유휴로 바꾸고 이벤트 1건, Rust는 중단으로 구분하고 0건이었다. `request_user_input`에서는 Swift가 진행 중으로 남고 Rust는 대기 이벤트 1건을 만들었다. 이 두 경우는 Rust의 상태 구분이 더 세밀하다.
- **수정 후 확인할 조건**　같은 파일의 정상 추가라면 새 경계가 확인될 때까지 유효한 진행 상태를 보존한다. 단일·다중 출력 모두 완료 1건, 다음 재검사 0건이어야 한다. 잘림·교체·다른 ID·중단에서는 과거 작업을 되살리면 안 된다.

## 2. 최근 활동과 최근 수집

표본을 현재보다 3·270·330·600초 전으로 각각 만들었다. 각 경우에 첫 수집과 변경 없는 재수집을 한 번씩 실행했다. Swift는 실제 `UsageStore.refresh`와 `CompanionSnapshotPublisher.localUsage`를 연결한 시험 실행 파일, Rust는 번들 앱의 오프라인 `--scan`을 썼다. 같은 기기의 현지 시간대인 Asia/Seoul에서 16개 결과 파일을 두 CLI로 각각 읽었다. **32회 읽기 모두 오늘 합계 1,200이었고 같은 파일에 대한 두 CLI의 판정도 일치했다.**

| 기록 나이 | 두 발행 파일의 저장 상태 | Swift가 만든 파일을 읽을 때 | Rust가 만든 파일을 읽을 때 |
|---:|---|---|---|
| 3초 | ready | ready | ready |
| 270초 | ready | ready | ready |
| 330초 | ready | ready | stale |
| 600초 | ready | ready | stale |

판정 시각을 고정한 별도 검사에서는 양쪽 모두 299·300초에서 ready, 301초에서 stale였다. [Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Services/CompanionSnapshotPublisher.swift#L240)는 `updatedAt`을 마지막 수집 성공 시각으로 기록한다. Rust는 [마지막 이벤트](../../../rust/crates/domain/src/periods.rs#L119)를 [갱신 시각](../../../rust/crates/runtime/src/history.rs#L317)에 넣는다. 두 구현 모두 그 필드로 [Swift 300초](../../../Sources/CodeRimShared/CompanionSnapshot.swift#L130)와 [Rust 300초](../../../rust/crates/contracts/src/freshness.rs#L66)를 판단한다. Rust [데스크톱도 같은 평가 함수를 쓴다](../../../rust/apps/desktop/src/engine/view.rs#L112). 화면에 언제 반영되는지는 별도 관찰이 필요하다.

[재작성 설계](../rust-architecture.md)는 오래된 측정값을 다시 내보내기만 했을 때 그 시각을 바꾸지 않도록 한다. 이 원칙을 유지해도 된다. 여기서 구별하려는 것은 원본을 **성공적으로 다시 검사한 경우**와 단순 재발행이다. 위 표는 마지막 활동 시각과 수집 성공 시각을 한 필드로 표현할 때 생긴 차이다.

**개선 제안**　성공적으로 원본을 다시 확인한 시각과 마지막 토큰 발생 시각을 분리한다. 600초 전 사용 기록도 방금 성공한 수집 직후에는 최신이어야 한다. 수집이 실제로 중단된 경우, 읽기 실패, 날짜·시간대 변경, 부분 이력 표시는 보존해야 한다.

## 3. 이전과 화면 이동

### 기록이 있는 시험판에서 이전을 찾는 경우

1. 새 시험판 저장소에서는 미연결·검색어 없음·화면 공유 해제 상태로 시작한다. 제공업체 목록에 원본 기록 이전이 보인다.
2. 시험용 Codex·Claude를 연결해 로컬 기록을 만든다. 두 서비스를 해제하고 제공업체 및 진단을 다시 연다.
3. 두 가지 창 크기에서 모두 연결 0개, `records` 존재, 이전 항목 없음이 관찰됐다. 진단에는 읽기 전용 복구가 남는다. 복구는 기존 Swift 기록을 이 저장소로 합치는 기능이 아니다.

비교 당시 목록 진입 조건(`view.rs` 676행), 진단과 복구 분기(`transfer.rs` 623행), [저장소 보호 조건](../../../rust/crates/migration/src/lib.rs#L299)을 함께 확인했다. 이 문제를 수정한 뒤의 [이전 화면](../../../rust/apps/desktop/src/engine/transfer/rows.rs#L168)과 [전환·복귀 결과](../macOS-restoration/data-results.md)는 따로 기록했다. 기존 데이터를 덮어쓰지 않는 보호 동작은 타당하다. 문제는 먼저 써 본 사람이 사본을 유지하며 이전으로 돌아갈 경로와 안내가 없다는 점이다. **기존 시험판 폴더를 지우는 해결책은 권하지 않는다.**

### 서비스 상세의 첫 위치

빈 검색에서 목록 아래 항목으로 스크롤하고 서비스 열기 버튼을 눌렀다. 두 창 크기에서 같은 7개 항목을 순서대로 열었다. 다음 숫자는 새 상세 문서의 상단으로부터 처음 보인 위치다. 0pt면 처음부터 보인다.

| 서비스 | 기본 872×604pt | 최소 464×380pt |
|---|---:|---:|
| IBM Bob | 0 | 40 |
| AWS Bedrock | 9 | 233 |
| Azure OpenAI | 0 | 173 |
| Doubao | 0 | 113 |
| OpenRouter | 0 | 128 |
| Groq | 0 | 53 |
| Antigravity | 0 | 173 |

[섹션·검색·검토 변경을 검사하는 단계](../../../rust/platform/macos/src/native/mod.rs#L414)와 [스크롤 위치 계산](../../../rust/platform/macos/src/native/settings.rs#L613)을 확인했다. 작은 창에서 Bedrock 상세의 전체 높이는 521pt, 보이는 영역은 288pt다. 맨 아래로 스크롤돼 첫 233pt가 가려진다. [실제 두 창 비교](screens.md#rust에서-작은-창으로-상세에-들어갈-때)에서 첫 내용의 차이를 확인할 수 있다.

위 두 시험은 제품 소스와 분리한 복사본에서만 탐색 단계와 위치 기록을 추가했다. 각 크기에서 기존 흐름에 서비스 7개 열기·목록 복귀를 더한 AppKit 버튼 동작 40회가 완료됐다. 서비스 해제는 시험용 엔진 동작으로 이어서 확인했다. 같은 화면에서 자동 갱신할 때는 위치를 유지하고, **다른 서비스 상세로 갈 때만 위로 이동**하는 것이 회귀 검사 기준이다.

## 4. 집계와 이전 정확성

### 합성 v18 데이터베이스

Swift 참조 수집기로 테스트용 `CodexMeter.sqlite`와 `Claude.sqlite`를 만들었다. Rust 데스크톱 번들의 `--preview-migration`과 확인값을 받는 `--migrate`를 빈 임시 저장소에서 순서대로 실행했다. 기준 시각은 2026-01-15 12시 UTC, 주 시작은 월요일이다. [입력과 기대값](../../../rust/compat/baseline/macos/verify.py)과 비교했다.

| 서비스 | 이벤트 | 오늘 | 이번 주 | 이번 달 | 전체 | 결과 |
|---|---:|---:|---:|---:|---:|---|
| Codex | 4 | 1,200 | 1,255 | 1,365 | 1,577 | 이전 전후 동일 |
| Claude | 2 | 189 | 324 | 324 | 324 | 이전 전후 동일 |

미리보기와 실제 활성화 보고서가 일치했다. 두 DB의 원본 해시가 변하지 않았으며 이전 전후 이벤트·모델·프로젝트·세션 수와 집계 요약도 일치했다. 이 검사는 작은 정상 DB 기준이다. 사용자가 가진 과거 데이터나 모든 스키마 버전을 검증한 결과로 확대할 수 없다.

### 불완전한 로그 사본과 모델 귀속

같은 세션의 누적치 100 → 120 → 150 중 120이 없는 사본과, 그 구간의 모델 전환 정보까지 남아 있는 전체 사본을 준비했다. 두 사본을 한 번에 읽지 않고 각각 추가한 뒤 수집했다.

| 읽은 순서 | Swift의 5.5 / 5.4 | Rust의 5.5 / 5.4 | 총량 |
|---|---:|---:|---:|
| 불완전 → 전체 | 150 / 0 | 130 / 20 | 150 |
| 전체 → 불완전 | 130 / 20 | 130 / 20 | 150 |

Swift 수집기를 분리 실행하고 Rust의 [순서별 정정 시험](../../../rust/crates/storage/src/accounting_tests/copies.rs#L72)을 돌렸다. 모델 단가가 다르면 같은 토큰 총량도 환산 비용이 달라질 수 있다. 실제 청구서와 대조한 결과는 아니다.

- 원본 폴더를 치운 별도 시험에서 Swift의 다시 집계는 150에서 0·사용 불가로 바뀌었다. Rust의 [재집계 시험](../../../rust/crates/storage/src/accounting_tests/rebuild.rs#L76)은 사라진 원본의 이력을 보존한다. 각 구현의 별도 표본을 사용했다.
- Rust의 [삭제 경계 시험](../../../rust/crates/storage/src/accounting_tests/corrections.rs#L119)에서는 누적 120까지 지운 뒤 마지막 150만으로 증가분을 확정할 수 없으면 보류했다. 근거를 보충한 뒤 30을 반영했다.
- 앱 내에서 특정 서비스의 로컬 기록을 지우면 [확인창](../../../rust/apps/desktop/src/engine/view.rs#L160)에 비활성 복구 사본도 폐기한다는 안내가 있다. [삭제 동작](../../../rust/apps/desktop/src/erasure.rs#L135)과 [정리 대상](../../../rust/crates/migration/src/recovery.rs#L313)을 보면 대상 서비스 외의 비활성 사본도 포함한다. 해당 범위는 소스에서 확인했다. 실제 사용자 데이터는 지우지 않았다.

## 5. CLI와 알림

각 앱의 번들 CLI에 [공통 검사](../../../Tests/Scripts/companion_cli_tests.py) 116건을 실행해 양쪽 모두 통과했다. 별도로 [Swift 원본의 비활성 행 생성 함수](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Services/CompanionSnapshotPublisher.swift#L154)와 전체 ID 순서를 이용해 두 서비스를 켠 70행 파일을 재구성하고, [Rust 번들이 실제 발행한 2행](../../../rust/apps/desktop/src/engine/jobs.rs#L358) 파일과 교차했다. 두 파일에 담긴 활성 서비스는 같은 Codex와 Claude다. 원본 앱 전체를 실행해 로그인 정보를 읽지 않았다.

| 발행 방식 | `--provider all` | `--provider both` | 미선택 `--provider copilot` |
|---|---|---|---|
| Swift 방식으로 구성 | 70행 중 68개 비활성 | 2행 | disabled 한 행, 종료 0 |
| Rust 실제 발행 | 2행 | 2행 | 행 없음, 종료 69 |

위 결과는 어느 CLI로 읽어도 같았다. 두 파일 × 세 선택자 × 두 CLI의 총 12회다. `providers --json`의 카탈로그는 양쪽 모두 70개다. Rust는 이름과 ID 외에도 필드·과금 여부·단위·한영 안내 등을 보낸다.

알림은 [Swift 판정기](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ThresholdNotifier.swift#L29)에 전달 결과를 기록하는 함수를 연결하고 [Rust의 동일 입력 시험](../../../rust/crates/domain/src/limits.rs#L176)과 비교했다. 79 → 100%는 Swift가 80과 100을 모두 요청하고 Rust가 100만 요청했다. 79 → 81 → 100%로 단계가 나뉘면 둘 다 80과 100을 한 번씩 요청한다. 시스템의 실제 배너 표시 개수와 구별해야 한다.

## 6. 처리 시간과 크기

### 이번에 다시 잰 수집기

[합성 입력 생성](../../../rust/compat/baseline/macos/benchmark.py#L24), [Swift 참조 실행 파일](../../../rust/compat/baseline/macos/Reference.swift#L81), [Rust 수집 예제](../../../rust/crates/storage/examples/collect.rs#L10), [자식 프로세스 측정](../../../rust/compat/measure.py#L16)을 썼다. 각 크기에 대해 같은 Codex JSONL의 SHA-256이 유지되는지 확인하고 Swift부터와 Rust부터를 번갈아 실행했다. 표의 수치는 각 6회의 중앙값이다. 실행마다 새 DB로 시작해 첫 수집, 변경 없는 재검사, 한 줄 추가를 차례로 진행했다. 각 단계에서 입력·캐시·출력 기대값을 검사했다.

| 조건 | Swift | Rust |
|---|---:|---:|
| 1만 건 첫 수집 | 0.590초 | 0.056초 |
| 1만 건 한 줄 추가 | 5.38ms | 5.13ms |
| 1만 건 프로세스 최대 RSS | 31.41 MiB | 11.80 MiB |
| 10만 건 첫 수집 | 6.889초 | 1.091초 |
| 10만 건 첫 수집 최소~최대 | 6.874~6.914초 | 1.083~1.113초 |
| 10만 건 한 줄 추가 | 63.23ms | 48.34ms |
| 10만 건 변경 없음 | 0.347ms | 0.086ms |
| 10만 건 프로세스 최대 RSS | 156.01 MiB | 21.35 MiB |

- 초기 10만 건은 중간값 기준 시간이 84.2%, 최대 RSS가 86.3% 줄었다. RSS는 세 단계를 포함한 프로세스의 최대 상주 메모리다. 특히 작은 표본에는 프로세스 자체의 비용이 섞인다.
- 변경 없는 재검사는 양쪽 모두 원본 파싱·검증 바이트가 0이었다. 10만 건에 한 줄 추가 시 양쪽 모두 289바이트를 새로 파싱했지만 검증 바이트는 각각 28,611,556과 28,611,267이었다. 최초 처리의 약 6.3배 차이를 평소의 모든 갱신에 적용할 수 없다.
- 단일 파일에 대한 두 수집기의 측정이다. 파일 수가 매우 많거나 네트워크를 함께 쓰는 환경, 전체 앱 실행, 배터리 사용량은 이 실험에서 알 수 없다. [기존 M2 결과](../evidence/M2.md)와는 다른 실행이다.

### 동일한 구조로 합산한 번들 파일 크기

| 구분 | Swift | Rust |
|---|---:|---:|
| .app 전체 | 112.09 MiB | 56.00 MiB |
| 주 실행 파일 | 104.36 MiB | 27.56 MiB |
| 위젯 확장 디렉터리 | 1.69 MiB | 18.60 MiB |
| 헬퍼 디렉터리 | 2.51 MiB | 5.19 MiB |
| 헬퍼에 포함된 CLI | 2.22 MiB | 3.17 MiB |
| 프레임워크 | 2.80 MiB | 2.97 MiB |
| 리소스 | 0.69 MiB | 1.57 MiB |

두 유니버설 번들에서 심볼릭 링크를 제외한 일반 파일의 논리 크기를 합산했다. 전체에는 서명 파일 등이 들어가며 CLI는 헬퍼의 부분 집합이다. 실제 디스크 할당량·설치 ZIP 크기·런타임 메모리와 다르다. 전체 크기는 약 절반이지만 위젯 확장과 헬퍼는 더 크다. 언어만으로 원인을 단정하지 않았다.

### 위젯 종류와 확장 번들

[Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRimWidget/CodeRimWidget.swift#L191)와 [Rust Preview의 Swift 확장](../../../rust/apple/Widgets/WidgetModel.swift#L5)에 모두 `CodexMeterUsageWidget`, `CodexMeterLimitsWidget`, `CodexMeterHistoryWidget`, `CodexMeterMetricWidget`이 남아 있다. 각 앱의 `Contents/PlugIns/*.appex/Contents/Info.plist`에서 읽은 `CFBundleIdentifier`는 각각 `dev.codexmeter.CodexMeter.widget`, `dev.coderim.CodeRim.RustPreview.widget`이다. [M7의 선택 복원 모의시험](../evidence/M7.md)과 Mac 데스크톱에 실제로 배치된 위젯의 자동 승계를 구별해야 한다. 후자는 검증하지 않았다.

### 기존 실험을 다시 읽은 결과

저장소의 [노치 시작 8쌍](../../../rust/compat/baseline/macos/panel-launch-v3.json)과 [노치 유휴 5쌍](../../../rust/compat/baseline/macos/panel-idle-v3.json)은 이번에 재실행한 수집기 실험과 구분했다. 오른쪽에 사용률 60%인 Codex 링 하나를 둔 별도 패널 실험이다.

- 표시까지의 중앙값은 Swift 232.123ms, Rust 81.997ms였다. 첫 표본은 Swift 356.905ms, Rust 544.597ms로 역전된다.
- 600초 유휴 동안 CPU 시간의 중앙값은 Swift 2,586ms, Rust 1.38ms였다. 인터럽트로 깨어난 횟수는 각각 2,034회와 6회였다. 유휴 관찰 구간이 겹치며 계정과 실시간 수집을 포함한 전체 앱 비교는 아니다.

## 7. 실행 내역과 남은 확인

| 검사 | 확인한 결과 |
|---|---|
| Swift XCTest 선별 | 화면·배치 11건 중 10건 통과, 임계치 10건·완료 16건·Codex 활동 25건 통과. 총 62건 중 61건 통과. |
| Rust 선별 단위 시험 | 수집·정정 5건, 한도 5건, 전환·세션 이동·회복·숨김 등 데스크톱 16건 통과. |
| Rust 번들 | 네이티브 자체 시험 통과. 제공업체 로고 70개, 메뉴·단축키·접근성 동작, 노치 네 변, 한글 입력, 6개 섹션을 5개 크기와 100~150% 글꼴로 확인했다. 연동 시험은 실제 버튼 26회, 차트 막대 7개, 숫자 행 13개를 포함한다. |
| 두 CLI 및 데스크톱 연동 | 위의 CLI 각 116건 통과. Rust [데스크톱 연동 15건](../../../rust/compat/desktop.py) 통과. macOS에서 실행한 시험이며 일부는 Windows용 데이터 형식을 함께 확인한다. |
| 별도 비교 | 300초 전후 고정 시계, 두 종류의 발행 파일, 활동 판독기, 이전과 스크롤 위치는 본문에 적은 별도 대조다. 일부 연동 경로는 겹치므로 총합을 만들지 않았다. |

**통과하지 않은 시험**　Swift [AnalyticsMetricLayoutTests 37행](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/AnalyticsMetricLayoutTests.swift#L37)의 Vision 문자 인식 검사에서 `110,000`이 정규화 뒤 `11000ą`로 인식됐다. 372·900pt 캡처를 직접 확인했을 때 330,000·220,000·110,000 및 전체 660,000이 보였다. 관찰상 문자 인식 문제로 보이지만 실패는 그대로 기록했다. [900pt 원본 화면](screens/cost-swift.png)

**검사 환경의 일시 오류**　Rust 데스크톱 연동 시험의 첫 실행은 앞서 쓰던 캡처 경로를 재사용해 파일 충돌 1건이 났다. 캡처 전용 환경 변수를 제거한 격리 환경에서 동일한 15건이 모두 통과했다.

**남은 범위**　실제 계정별 접근·요금제 응답, 유료 조회, 여러 물리 디스플레이와 전체 화면 전환, OS 승인·배너·터미널 탭 이동, VoiceOver 실사용, 설치된 WidgetKit 갱신, 실기 iPhone·릴레이, Intel과 macOS 14 실행, 배포 서명·공증·업데이트는 확인하지 않았다. 권한 응답을 기다리는 사이 Rust에서 다음 배너가 이전 배너를 대체할 가능성도 [전송 조건](../../../rust/platform/macos/src/native/notifications.rs#L94)으로만 확인했다. 소스 비교나 선별 검사를 출시 승인으로 해석할 수 없다.
