# Rust 목표 구조와 데이터 이전

[실행 계획](plan.md) · [현행 구조](architecture.md) · [기능 검토표](features.md) · [추천 근거](recommendations.md)

**시험판 구조**  데스크톱 앱 프로세스 안에 Rust 엔진 하나를 둔다. 엔진이 기록·계정·한도·활동을 갱신하고, 화면과 알림·내보내기는 각각 필요한 결과를 구독한다. 앱이 종료되면 수집도 끝난다. CLI와 Mac 위젯은 마지막으로 게시한 파일을 읽는다. 첫 버전에서 별도 상주 서버나 로컬 HTTP API는 도입하지 않는다.

## 1. 실행 구조

```mermaid
flowchart TB
  Shell["Mac 메뉴·Win 트레이·노치·설정"] -->|사용자 명령| App["Rust 실행 조정기"]
  OS["파일 이벤트·시계·절전 복귀"] --> App
  App -->|범위 제한 읽기| Ingest["Codex·Claude 수집"]
  Ingest --> Domain["순수 계산과 규칙"]
  Domain -->|정규화된 이벤트| Writer["저장 작업자"]
  Writer --> DB[("새 SQLite 저장소")]
  DB -->|커밋된 집계| State["현재 상태와 버전"]
  App --> Provider["제공업체·계정 어댑터"]
  App --> Sessions["활동 감시기"]
  Sessions --> State
  Provider -->|계정과 요청 버전 확인| State
  State --> View["화면 표시 모델"]
  View --> Shell
  State --> Alerts["알림 판정"] --> Sender["OS 알림·소리"]
  State --> Export["OS별 연동 파일"] --> Readers["CLI·Mac 위젯"]
  State --> Share["모바일 공유 필드 선택"] --> Relay["릴레이"] --> Phone["iPhone"]
```

**중요한 경계**  로컬 사용량 DB에는 계정 한도·ChatGPT 프로필·모바일 공유 결과를 합산하지 않는다. UI가 닫혀도 명시적으로 켠 알림은 동작한다. 스냅샷이 새로 생성돼도 원본 측정 시각은 그대로 둔다. 화면에서 보이는 값 전체를 그대로 외부에 게시하지 않는다.

<a id="workspace"></a>
## 2. 저장소 배치와 소유권

[Rust 작업 공간](../../rust/)을 기준으로 한다. 기존 제품 소스와 [정규화 실험](../../Experiments/Normalization/)은 비교·복구 자료로 남긴다. 제품 런타임과 검사 전용 의존성을 분리한다.

```text
rust/
  Cargo.toml                    Cargo workspace
  Cargo.lock
  rust-toolchain.toml
  apps/
    desktop/                    Mac·Windows 실행 진입점과 의존성 조립
    cli/                        기존 명령, watch, doctor
    claude-bridge/              상태 줄·세션 이벤트 처리
    update-worker/              Windows 업데이트 실행기
    relay/                      Worker API·예산·SQLite 정책, Wasm과 JS 어댑터
    site/                       제품 사이트 생성과 브라우저 동작
  crates/
    domain/                     사용량·기간·가격·한도·알림 규칙
    ingest/                     JSONL 파서와 세션별 상태
    storage/                    SQLite 저장·조회·버전 관리
    migration/                  구버전 읽기와 검증, 전환·복구
    providers/                  서비스별 어댑터와 등록 정보
    runtime/                    갱신 조정, 계정·활동 상태, 이벤트
    presentation/               노치·분석·설정 표시 모델
    contracts/                  CLI·위젯·모바일 버전별 형식
    mobile/                     페어링·동기화·기기 선택 상태
  apple/                        Apple 호스트·위젯·iOS 선언과 빌드·검증 도구
  platform/
    macos/                      AppKit 창·시스템 통합
    windows/                    Win32 창·시스템 통합
    apple-bridge/               Swift에서 호출하는 좁은 정적 라이브러리 경계
  compat/                       합성 DB·기대 출력·플랫폼 차이 회귀 검사
  xtask/                        검증 대장·로컬 통합 검사·산출물 대조
```

| 의존성 방향 | 책임과 제한 |
|---|---|
| `domain` | 시간·달력·단가·이전 상태를 인수로 받는 계산이다. 파일, DB, 네트워크, 시스템 시계, GUI에 접근하지 않는다. |
| `ingest → domain` | 크기가 제한된 입력에서 정규화 후보와 다음 체크포인트를 만든다. 호출자가 실제 읽기와 커밋을 담당한다. |
| `storage → domain, ingest`, `migration → storage, ingest, domain, contracts` | 저장 모델과 분석 조회를 제공한다. 구버전 DB를 아는 코드는 migration으로 제한한다. |
| `providers → contracts` | 서비스별 요청·응답을 공통 측정값과 실패 사유로 변환한다. 화면을 직접 열거나 데이터를 임의로 다시 수집하지 않는다. |
| `runtime → domain, ingest, storage, providers, contracts, presentation` | 갱신과 신원 확인, 설정·권한, 분석·활동·작업 큐를 제공한다. 데스크톱에서 서비스·OS 보관소와 UI를 조립한다. |
| `presentation` | 플랫폼 공통 표시 형식과 명령, 기하·행·차트·접근성 모델이다. 제품 크레이트에 의존하지 않는다. 계정·이름 표시와 구간 선택은 화면을 만드는 엔진에서 처리한다. |
| `cli → contracts` | 일반 조회와 doctor에 수집기·계정 저장소·서비스 클라이언트를 링크하지 않는다. Win의 기존 Claude 명령은 별도 도우미로 전달한다. |
| `mobile → contracts`, `apps/relay` | 릴레이 규칙과 Wasm의 소유자가 같아 한 패키지로 통합했다. 서버의 `mobile`·`contracts` 의존성은 교차 검사에만 사용한다. 서버와 iPhone은 데스크톱 수집기와 사용자 DB를 링크하지 않는다. |

**디렉터리 교체 순서**  [Swift UsageCore](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Sources/CodeRimUsageCore)와 [C# UsageCore](../../Windows/src/CodeRim.UsageCore/)를 domain·ingest로 대체한다. [UsageStore](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/UsageStore.swift), [NotchUsageStore](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchUsageStore.swift), [DashboardStore](../../Windows/src/CodeRim.Windows/ViewModels/DashboardStore.cs)의 갱신·계정 규칙은 runtime으로 모은다. [기존 한도 어댑터](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchLimitAdapters.swift)의 값 변환은 providers, 카드·차트와 표시 상태는 presentation으로 이동한다. [CodeRimShared](../../Sources/CodeRimShared/)의 외부 형식은 contracts, 모바일 연결 수명은 mobile에서 담당한다.

서비스 70개의 공개 식별자와 연결 정보는 [contracts](../../rust/crates/contracts/), 요청·파싱은 [providers](../../rust/crates/providers/)로 분리했다. [의존성 검사](../../Scripts/verify_rust.py)가 플랫폼 역참조와 CLI의 제품 의존성을 검증한다.

<a id="platforms"></a>
## 3. 구현 기술과 Rust의 경계

시험판은 OS 호출, 배포 도구와 정적 리소스를 아래 위치에 둔다. 제품의 갱신·저장·계정·알림 판정, CLI와 공유 규칙은 Rust가 담당한다. 각 결과의 실제 확인 범위는 [M8 증거](evidence/M8.md)와 [완료 조건](acceptance.md#m8)에 구분한다.

| 범위 | 담당 코드 | 선택 이유와 검증 경계 |
|---|---|---|
| Mac 메뉴·노치·설정 | [Rust AppKit](../../rust/platform/macos/src/native/)과 [호스트](../../rust/apple/Mac/HostServices.swift) | objc2로 창·그리기·접근성·포커스를 제어한다. Swift 호스트는 SMAppService 로그인 항목, Sparkle와 위젯 등 Apple 프레임워크 등록·호출을 담당한다. 사용자 요청에 따른 별도 CLI 프로필 실행용 명령은 같은 디렉터리의 리소스다. |
| Windows | [Rust Win32](../../rust/platform/windows/src/)와 [업데이트 실행기](../../rust/apps/update-worker/src/) | Win32 표준 컨트롤과 GDI·GDI+로 목록·키보드·링·차트를 구현했다. 초기 구상의 Direct2D 전용 렌더러를 두지 않았다. OS의 컨트롤 접근성, DPI·고대비·스크린 리더 동작은 Windows에서 확인한다. Windows Installer·프로세스·서명 확인은 별도 실행기와 Win32 경계에서 처리한다. |
| Apple 공통 | [정적 라이브러리](../../rust/platform/apple-bridge/src/)와 [선언](../../rust/apple/Shared/) | SwiftUI에서 Rust 상태를 호출하는 C ABI다. 입력은 호출 중에만 빌리고 응답은 길이 제한과 요청 핸들로 관리한다. 취소·해제·중복 호출·패닉을 처리한다. |
| Mac 위젯 | [Widgets](../../rust/apple/Widgets/) | WidgetKit·AppIntents 확장 선언과 SwiftUI 화면이 필요하다. R4의 네 종류를 남겨 기존 선택 단위를 보존하고 표시값 계산을 Rust로 통합했다. 시험판 ID의 설치가 기존 위젯 구성을 자동 이전하지는 않는다. |
| iOS | [Phone](../../rust/apple/Phone/), [PhoneShared](../../rust/apple/PhoneShared/), [Live](../../rust/apple/Live/) | SwiftUI 화면, QR 카메라, Keychain·URLSession, ActivityKit 등록·푸시 수신과 잠금 화면 확장이다. [mobile](../../rust/crates/mobile/)이 연결, 요청, 저장할 상태와 표시 우선순위를 결정한다. |
| 릴레이 | [Wasm](../../rust/apps/relay/src/), [Worker](../../rust/apps/relay/worker/) | Rust가 API·예산·기기·필터·푸시 판정을 소유한다. JS는 Cloudflare의 Fetch, SQLite Durable Object, 알람·푸시 전송과 모듈 로드를 연결한다. 원래 릴레이는 검증과 복귀 자료다. |
| 사이트 | [생성기·검색](../../rust/apps/site/README.md), [정적 파일](../../website/) | 한영 HTML·JSON과 검색은 Rust에서 만든다. HTML·CSS·로고 및 브라우저 이벤트와 Wasm 미사용 시의 로컬 필터는 정적 사이트에 남긴다. 공개 사이트의 정식 다운로드와 배포 설정은 보존한다. |
| 공통 리소스 | [가격 규칙](../../rust/crates/domain/src/pricing.rs), [기준 가격표](../../Windows/src/CodeRim.Core/Resources/pricing.json), [Mac](../../Sources/CodeRim/Resources/)·[Windows](../../Windows/src/CodeRim.Windows/Assets/) 자산 | 기존 리소스 디렉터리의 자산을 빌드 때 사용한다. 제품은 원본 프로젝트의 실행 파일이나 서비스 코드를 불러오지 않는다. [의존성 고지](../../rust/dependencies.py)와 플랫폼별 리소스 검증을 함께 실행한다. |
| 빌드와 검증 | [xtask](../../rust/xtask/), [Apple](../../rust/apple/README.md), [Windows](../../rust/platform/windows/packaging/README.md), [후보 검사](../../rust/compat/PACKAGES.md) | Python·PowerShell·셸은 Xcode·WiX·MSIX SDK·패키지 서명·인벤토리·해시 도구를 호출한다. Swift·.NET·Node 비교용 입력과 실행기는 제품에서 분리한다. |

[도구 체인](../../rust/rust-toolchain.toml)과 [Cargo.lock](../../rust/Cargo.lock)을 고정한다. 파일·DB와 네트워크는 rusqlite·serde·reqwest·jiff 등 공통 라이브러리를 사용한다. 서비스 사용자 입력과 가격 연산은 별도 검증한다. CLI는 화면 표시 폭과 기존 옵션 계약에 맞춰 독립 처리한다.

공통 크레이트에서 직접 메모리 조작을 하지 않는다. OS FFI는 플랫폼·Windows 도우미에 둔다. Wasm의 포인터·길이 경계는 [릴레이](../../rust/apps/relay/src/wasm.rs)에서 다루며 [사이트](../../rust/apps/site/src/lib.rs)의 네 내보내기 이름만 Rust 2024의 `unsafe` 속성을 사용한다. 사이트 검색에는 유니코드 스칼라와 플래그만 전달한다.

## 4. 실행 계약

### 4.1 명령과 상태

| 입력 | 처리 | 결과 |
|---|---|---|
| `Refresh(provider, reason)` | 같은 서비스·계정에 실행 중인 요청은 하나로 합친다. 명시적 요청과 자동·주기·복귀 요청을 구별한다. | 성공한 측정 또는 마지막 성공 시각을 가진 실패 상태 |
| `Import(source, epoch)` | 파일 세대, 직전 읽은 위치, 삭제 세대를 확인한다. 소스별 짧은 배치로 읽고 DB 커밋 뒤에만 위치를 전진시킨다. | 바뀐 기간의 분석 캐시 무효화, 새 로컬 합계 |
| `SwitchAccount` | 영향 미리보기 → 수동 확인 → 기존 요청 무효화 → OS별 전환 → 신원 확인 → 재조회 순서다. | 검증 전에는 성공으로 표시하지 않는다. 다른 계정의 값은 노치·CLI·위젯에서 즉시 제외한다. |
| `SetVisibility`, `SetAlerts` | 화면, 임계치 알림, 작업 알림, 모바일 구독을 각각 계산한다. | 숨김으로 화면 타이머를 멈춘다. 사용처가 남은 감시기만 유지한다. |
| `RemoveProvider` | 해당 서비스의 예약·요청과 게시한 측정값을 무효화한다. | 원래 도구의 로그인, 저장 계정, 로컬 이력은 유지한다. |
| `ClearHistory` | 서비스별 쓰기를 직렬화하고 삭제 세대를 올린다. 기준 시각과 제외 ID를 저장하고 진행 중인 오래된 수집 결과를 거절한다. | 과거 데이터가 검색·재집계·내보내기에서 돌아오지 않는다. 원본 로그는 그대로 둔다. |

**동시성**  UI 스레드는 명령 발행과 렌더링만 한다. 상태 변경은 하나의 조정기에서 순서대로 처리한다. 파일·SQLite 작업은 네트워크와 분리한 작업자에서 실행한다. 쓰기는 DB별 한 곳에서 처리하고 읽기는 확정된 버전을 본다. 진행률은 최신 값으로 합칠 수 있지만 계정 변경·삭제·알림 이벤트는 순서대로 처리한다.

**오래된 결과 처리**  계정과 설정이 바뀔 때마다 버전을 올린다. 응답에 포함한 서비스 ID, 계정 버전, 설정 버전이 현재와 다르면 캐시·화면·알림·스냅샷을 모두 갱신하지 않는다. 계정 A에 적용한 요청 제한 시간을 계정 B에 넘기지 않는다. 수동 모드에서도 로컬 날짜 변경에 따른 재계산과 사용자가 요청한 새로고침은 가능하다.

**알림 판정**  계정·서비스·한도 구간·초기화 주기로 마지막 알림 단계를 구분한다. 새 측정이 여러 단계를 한 번에 넘으면 가장 높은 단계 한 건만 보낸다. 오래된 캐시를 다시 읽거나 앱을 재시작했을 때 같은 알림을 반복하지 않는다. 초기화 시각의 미세한 변동과 실제 새 주기를 구별한다. F3은 회복 대기 중인 동일 한도에서 새 성공값이 잔여량을 확인한 경우만 발생한다.

### 4.2 공통 데이터와 외부 출력

| 내부 모델 | 중요한 필드와 조건 |
|---|---|
| `UsageEvent` | 서비스, 원본 계열과 이벤트 ID, 발생 시각, 입력·출력·캐시, 선택적 캐시 쓰기, 모델·세션·프로젝트 식별자. 정수 범위를 검사하고 전체는 입력+출력으로 계산한다. |
| `LocalSummary` | 기기 범위, 기간 시작·종료, 시간대, 주 시작일, 합계, 품질, 원본 갱신 시각과 기간 계산 시각. 일광 절약 시간 전환을 현지 달력으로 처리한다. |
| `ProviderReading` | 서비스 ID, 계정 범위, 상태, 원본 측정 시각, 대표 한도 ID, 기간별 단위·값·상한·초기화. 미확인 수치와 실제 0을 구분한다. |
| `ProfileHistory` | 현재 계정과 서버 기준일을 가진 메모리 전용 값. 별도 동의가 없거나 계정이 바뀌면 비운다. |
| `CostEstimate` | 통화, 가격표 버전, 환산 금액, 포함 범위, 빠진 모델. 일부만 계산할 수 있으면 부분 합계로 표시한다. |
| `SessionActivity` | 서비스, 상위 관계, 출처, 진행·대기·종료·미상, 근거 시각. 화면용 이름과 공유용 필드는 분리한다. |

- **데스크톱**  UI에는 현재 상태에서 필요한 필드만 전달한다. 기기에 표시하는 계정명, 프로젝트명과 대화 제목은 새 알림과 접근성 라벨에도 사용할 수 있다. 인증값은 전달하지 않는다.
- **CLI·위젯**  내부 구조를 직렬화하지 않고 [Mac v1](../../Sources/CodeRimShared/CompanionSnapshot.swift), [Windows v1](../../Windows/src/CodeRim.Core/Services/CompanionFile.cs) 변환기를 따로 둔다. 같은 버전 번호라도 필드와 상태가 다르다. Windows 재시작용 캐시와 공개 출력을 구분한다. 마지막 정상 파일을 원자적으로 교체한 뒤 위젯 갱신을 요청한다.
- **모바일**  [MobileModels](../../Sources/CodeRimShared/MobileModels.swift)의 Unix 초와 선택 필드를 유지한다. 전체 앱 모델을 전송하지 않는다. 기기별 마지막 값만 공유하고 제목은 기본 제외한다. 컴퓨터에서 제목이 보여도 휴대폰으로 보내려면 별도 동의가 필요하다.

### 4.3 제공업체 70개를 유지하는 방법

[기존 ID](providers.md)별로 `id`, 표시 이름, OS별 기능, 허용된 연결 방식, 과금 가능 여부, 단위, 로고·안내 경로, 테스트 입력을 한 카탈로그에 둔다. 여기에 계정 정보나 비밀값은 넣지 않는다. 앱 목록, CLI 인수, 위젯 선택, 사이트 표, 테스트 대상 목록을 생성하고 중복·누락·기존 ID 재사용을 CI에서 막는다.

1. 연결 안내, 실제 측정, 오류 분류, 표시 규칙을 분리한다. 어댑터는 화면·알림을 직접 조작하지 않는다. 취소와 재시도 시 기존 정상 연결을 보호한다.
2. [Mac의 CodexBar 의존성](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Providers/ExtendedProviderCatalog.swift)과 [Windows의 16개 스크립트](../../Windows/src/CodeRim.Core/Providers/ScriptProviders.cs)는 이식 검증 기준으로 사용한다. 합성 응답을 기존 구현과 Rust에 넣어 결과를 비교하고, 통과한 서비스부터 제품의 이전 런타임 의존성을 없앤다.
3. 각 서비스마다 성공·빈 값·만료·권한 거절·요청 제한·잘못된 응답·취소·설정 교체를 구분한다. 자동화는 합성 입력으로 진행한다. 사용자 승인과 OS의 기존 권한 범위를 유지한다. 과금 가능 동작은 초기 상태와 진단에서 비활성화한다.
4. 마지막 서비스 이식 후 코드·패키지에서 불필요한 런타임과 리소스를 정리한다. 재사용한 코드, 로고와 자산의 [고지](../../NOTICE)는 추적한다.

<a id="migration"></a>
## 5. 데이터 이전과 되돌리기

**원칙**  기존 DB에 새 테이블을 추가하지 않는다. 시험판은 별도 앱 ID와 데이터 폴더, CLI 명령, 스냅샷 경로를 사용한다. 운영 자동 시작, 기존 Claude 설정, CLI 링크, 업데이트 피드와 위젯 등록을 바꾸지 않는다.

### 기존 데이터에서 새 DB로

| 입력 | 변환과 검사 |
|---|---|
| [Mac 스키마 18](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Persistence/SQLiteSchema.swift) | CodexMeter.sqlite와 Claude.sqlite를 각각 변환한다. 이벤트, 세션 카운터, 읽은 위치, 상속 재생, 분석 보강 상태, 부분 근거, 삭제 기준을 보존한다. |
| [Windows 스키마 2](../../Windows/src/CodeRim.Core/Services/UsageRepository.cs) | usage.sqlite를 제공업체별로 분리해 읽는다. 이벤트, 제외 ID, 기준 시각, 보정 이력, 첨부 수와 세션 관계를 변환한다. Mac 전용 체크포인트를 임의로 채우지 않는다. |
| 이전·미래 스키마 | 지원하는 과거 버전은 복사본에서만 단계별 변환한다. 모르는 버전, 손상, 권한 부족은 구체적인 진단을 내고 전환을 멈춘다. 빈 데이터베이스로 대체하지 않는다. |
| 설정·계정 | 선택·순서·음소거·주 시작일·기존 숨김 동작을 옮긴다. 저장 계정은 OS 보관소에 둔다. 새 앱에서 접근할 수 없는 항목은 재연결 필요로 표시한다. |
| 호환 ID | [이전 브랜드 이름 호환 규칙](../REBRANDING.ko.md)에 따라 정식 설치용 ID·위젯 종류·URL·저장 이름을 관리한다. 별도 시험판 ID와 정식 전환 ID를 구분한다. |

새 저장소는 서비스별 DB를 사용한다. 최소 구성은 이벤트, 세션 관계, 읽은 위치, 누적 상태, 제외 ID, 삭제 세대, 품질 근거, 이전 이력이다. 과거 ID의 생성 방식을 표시하고 [기존 프로젝트 식별 규칙](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Sources/UsageStorageIdentity.swift)과 연결 가능성을 검증한다. 토큰 DB에 원문·전체 경로·첨부 바이트·로그인 정보를 새로 넣지 않는다.

현재 구현은 [SQLite 형식 3](../../rust/crates/storage/src/history_v3.sql)을 사용한다. 형식 1과 2는 읽기 전용으로 조회할 수 있다. 쓰기 연결에서만 형식을 올린다. [파일별 소유 관계](../../rust/crates/storage/src/origins.sql)는 교체된 입력의 기존 기여분과 다른 사본이 증명하는 사용량을 구분한다. [누적값의 연속성](../../rust/crates/storage/src/continuations.sql)을 기록해 중간 사용량이 빠진 사본도 이전 삭제 기준을 지킨다. [대화 활동](../../rust/crates/storage/src/conversation.sql)은 프로필 단위로 분리한다. 본문·인수·사진·원본 경로를 저장하지 않는다. 색인의 제목과 프로젝트 이름은 조회 시점의 메모리에서 결합한다.

삭제를 확인하면 [삭제 요청](../../rust/apps/desktop/src/erasure.rs)을 시험판 루트에 원자적으로 기록한다. 서비스, DB 인스턴스 식별자, 삭제 세대와 시각만 담는다. 화면·연동 파일의 해당 로컬 투영을 비우고 비활성 사본을 검증해 정리한 뒤, 전용 쓰기 작업자가 삭제와 제외 기준을 함께 커밋한다. 공개 결과와 DB 반영이 모두 끝나면 요청을 제거한다. 중단 시 첫 수집보다 먼저 이어가며 이미 커밋한 삭제를 반복하지 않는다. 요청이 남은 동안 읽기 전용 복구 보고서는 해당 기록을 내보내지 않는다. 다른 DB로 바뀌었으면 복구 사본과 DB를 보존한다.

### 전환 절차

| 순서 | 작업 | 실패할 때 |
|---|---|---|
| 1. 조사 | 앱 버전, 스키마, 예상 공간, 지원 서비스, 재연결 필요 항목을 읽는다. 원본 위치와 시험판 위치가 다름을 확인한다. | 조사 결과만 반환하고 쓰기 작업을 시작하지 않는다. |
| 2. 복사 | 읽기 전용 연결에서 일관된 복사본을 만든다. WAL을 무시한 파일 단순 복사를 피한다. [SQLite Backup API](https://www.sqlite.org/backup.html) | 잠금·공간 부족 시 임시 복사본을 정리하고 재시도한다. |
| 3. 변환 | 삭제 기준·제외 ID를 먼저 옮긴다. 그다음 이벤트, 세션 관계, 보정 근거, 체크포인트를 변환한다. 완료 구간을 기록해 재실행을 멱등하게 만든다. | 원본을 보존하고 임시 DB만 폐기하거나 검증된 구간부터 재개한다. |
| 4. 대조 | 같은 기준 시각·시간대·가격표로 서비스별 일·주·월·전체, 모델·프로젝트·세션 수치와 품질을 대조한다. 원본 로그가 사라진 기록도 별도 집계한다. | 설명되지 않은 차이가 있으면 보고서에서 구간과 원인을 표시하고 전환하지 않는다. |
| 5. 미리보기 | 이전 가능·부분·미지원·재연결 항목을 보여 준다. 사용자는 취소하거나 계속한다. 시험판에서는 새 DB만 조회한다. | 취소 시 기존 앱과 등록 상태는 그대로다. |
| 6. 정식 교체 | 기존 앱 쓰기를 중지하고 동시 실행을 막는다. 원본 변경 여부를 다시 확인해 필요하면 새 복사본으로 2–5를 반복한다. 검증된 DB 묶음을 활성화하고 OS 등록 변경을 순서대로 기록한다. | 교체 도중 재시작하면 마지막 완료 지점을 읽고 미완료 단계만 복구한다. |
| 7. 확인 | 첫 실행, 신규 기록 한 줄, 중복 없는 재시작, CLI·위젯·계정 분리, 업데이트와 사용자 삭제를 점검한다. | 신규 배포를 멈추고 아래 복구 절차를 적용한다. |

**재수집보다 보존을 우선한다.** 기존 DB에만 있는 이벤트는 그대로 옮긴다. 원본과 체크포인트가 일치하면 저장 위치 이후만 읽는다. 파일 교체나 체크포인트 불일치가 있으면 별도 영역에서 재생한다. 기존 ID와 대응되는 행만 병합하고, 판정할 수 없는 구간은 부분 상태로 남겨 두 번 더하지 않는다. 구버전·신버전의 숫자 차이를 새 계정 활동으로 간주하지 않는다.

**롤백은 시점에 따라 다르다.**

- **전환 직후 새 쓰기가 없을 때**  새 앱을 종료하고 이전 활성 경로와 설치 등록을 복원한다. 사용자가 그 사이 바꾼 설정은 덮어쓰지 않는다.
- **새 기록이나 삭제가 생긴 뒤**  구버전 DB로 단순 복귀하면 새 기록이 사라지거나 삭제 기록이 살아날 수 있다. 새 DB를 보존하고 복사본에서 변경분과 삭제 기준·제외 ID를 구버전 형식으로 재적용한 뒤 합계를 대조한다. 계정 상태는 최신 OS 보관소에서 다시 확인한다. 역변환을 증명할 수 없으면 자동 복귀를 중지하고 새 DB의 읽기 전용 복구 화면을 제공한다.
- **백업과 삭제**  정식 전환 후 사용자가 기록을 지우면 복구용 사본에도 같은 삭제가 적용되거나 해당 사본이 폐기되어야 한다. 복구 사본 목록과 보관 기한을 보여 주고 롤백 검증 종료 후 앱이 만든 임시 사본만 정리한다. 시험판은 기존 설치와 데이터가 분리됨을 명시한다.

## 6. 모바일과 배포의 전환 순서

1. [현재 릴레이](../../MobileRelay/src/worker.mjs)의 합성 요청과 기대 응답을 고정한다. 기존 클라이언트와 새 클라이언트가 각각 기존·신규 릴레이와 통신하는 네 조합을 시험한다.
2. [기존 Worker 설정](../../MobileRelay/wrangler.toml)의 Pages 진입점, Durable Object 이름·저장 구조, 무료 플랜 예산, 연결 만료와 APNs 설정을 보존한다. 시험 환경의 푸시는 모의 처리하고 운영 푸시를 중복 발송하지 않는다.
3. 서버가 구·신 클라이언트를 모두 지원하는 상태에서 데스크톱과 iPhone을 교체한다. 이전 버전이 읽지 못하는 필드 삭제와 저장 형식 변경은 복구 기간 뒤로 미룬다. 푸시 누락 시 전경 조회가 계속되는지 확인한다.
4. Mac은 기존 Sparkle 업데이트 신뢰와 앱 번들 구성을, Windows는 기존 설치 채널·MSI·업데이트 검증과 복구를 유지한다. [Mac 릴리스 절차](../RELEASING.ko.md) · [Windows 절차](../WINDOWS.ko.md)
5. 릴리스 후보에서 사이트·양쪽 언어 문서·설치 명령·아키텍처별 링크를 대조한다. 정식 산출물을 검증한 뒤 공개 다운로드를 전환한다. 구버전 소스와 회귀 입력은 보존한 뒤 제품 의존성만 단계적으로 제거한다.
