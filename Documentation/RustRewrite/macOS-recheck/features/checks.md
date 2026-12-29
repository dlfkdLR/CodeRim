# 확인 범위와 재현 방법

[기능 요약](../features.md) · [동작 113개](workflows.md) · [서비스 70개](providers.md) · [실행한 테스트 목록](tests.tsv) · [측정값](readings.csv) · [작업 감시 시각](timings.csv)

## 기준본을 식별한 방법

2026년 12월 28일 UTC에 Swift 2.1.41의 `Sources/`를 `6ae4bb71`과 대조했다. 차이가 없었다. Swift 확장 서비스 목록은 [카탈로그 변환](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Providers/ExtendedProviderCatalog.swift#L7)과 로컬에 준비된 CodexBarCore `51ed16bdd3abe35ec53af99818e1b5f0d2a631d3`의 69개 등록을 읽었다. 이름이 다른 ID와 Ollama Local을 반영한 결과를 [공용 Swift 열거형](../../../../Sources/CodeRimShared/CompanionProviderID.swift) 및 [Rust 카탈로그](../../../../rust/crates/contracts/resources/providers.json)와 대조했다.

Rust는 작업 트리와 `.build/rust-rewrite/mac-preview-xvhtddje/CodeRim Preview.app`이 대상이다. `macos-build.json`에 명시된 입력 파일 252개가 현재 트리에서 모두 같은 SHA-256이었다. [이전 검증 기록](../../macOS-restoration/results/verification.json)과 빌드 기록·압축 파일을 대조하고, 압축을 풀지 않고 앱 본체·CLI·Claude 도우미·위젯 실행 파일·앱 Info.plist의 바이트를 현 번들과 비교했다. [화면 담당의 별도 식별 결과](../ui/provenance.json)와 일치했다.

| 대상 | SHA-256 |
|---|---|
| 빌드 입력 모음 | `aaddb4cf69c5d9bc39e38c366ced89a92f9b01cee6d0e254662bef63199dd58c` |
| 빌드 기록 | `1e6e61f09654d960a91404f6b947df3c4b61eb787c01a73abad37b267eaaa849` |
| 배포용 압축 파일 | `72d9dcde48c9e4b0b5bc05affc4fb23005e3402ff90ef065bcdb6bb5c157c82d` |
| 데스크톱 실행 파일 | `2b8e491799544c30f82db102643bba7da2ce8ec70f229e9e9c2faa4c37f810c0` |
| CLI 도우미 | `d1de475fb9043e836129c172a5ad31230e24902a50eb62234193c6a6ad2137aa` |

이 번들은 Apple Silicon·Intel용 2.1.41-rust.1, 빌드 20141.1, 최소 macOS 14, 임시 서명, 자동 업데이트 피드 미설정이다. 앱 본체를 일반 모드로 실행하지 않았다. 기능 검사는 임시 홈·합성 자료와 도구별 테스트를 썼다. 기존 앱·실계정·사용자 로그·실제 알림·현재 창·로그인 항목·연결된 폰에 접근할 필요가 없었다. Swift의 사용자 흐름은 실제 제품 진입점과 코드를 따라갔고, 그림과 상호작용의 직접 대조는 [화면](../ui.md)과 [모션](../motion.md)의 범위를 따른다.

## 이번에 새로 돌린 검사

기존 Rust 테스트 **478개**가 통과했다. [테스트 이름과 대상](tests.tsv)은 패키지·대상·이름의 고유 조합이다. 여러 플랫폼에 적용되는 공통 검사와 Windows 분기를 포함한다. 서비스 수나 Mac 화면 수로 환산하지 않았다. 같은 검사를 반복한 결과와 아래의 임시 테스트 5개는 478개에서 제외했다.

| 테스트 영역 | 개수 | 무엇을 봤나 |
|---|---:|---|
| 데스크톱 | 138 | 첫 실행·연결·상태 전환·알림·작업 이동·사용량·기록·공유 |
| 제공업체·Claude 상태 줄 | 86 + 8 | 모의 응답·단위·실패·계정 불일치·상태 줄 복원 |
| 저장·수집·이전 | 80 + 20 + 40 | 회전·중복·재집계·삭제 경계·재시작·전환 원자성 |
| 실행 시 동작·공유 형식 | 28 + 11 | 긴 작업·확인 시각·기간·경고·공용 v1·70개 식별자 |
| 표시·위젯 | 16 + 4 | 값·접근성·모션의 계산·위젯 시간표와 수명 |
| 휴대폰 | 42 | 대역을 사용한 연결·전송·만료·복구 |
| 명령줄 | 5 | 프로세스의 데이터·표시·오류·진단 |

## 사용자 동작으로 좁힌 다섯 검사

**① 개요 → 사용량·프로젝트·세션** · [추가 검사](probes/usage_dashboard.rs)는 현재와 10일 전의 서로 다른 두 프로젝트에 각각 1,200·900토큰을 기록했다. [Mac용 버튼](../../../../rust/apps/desktop/src/engine/view/dashboard.rs#L466)이 화면 모델에 있는지 확인한 뒤 해당 명령을 호출했다. 사용량은 오늘, 프로젝트·세션은 각각 7일 1,200으로 열렸다. 프로젝트를 30일, 세션을 전체로 바꾸면 각각 2,100이며, 뒤로 가면 개요다. [기본 범위](../../../../rust/crates/runtime/src/analytics.rs#L48)가 [대상별 이동](../../../../rust/apps/desktop/src/engine/usage.rs#L274)에 쓰여 생긴 차이다. [두 화면](../ui/two-projects.png)에서 기록이 빠져 보이는 현상을 별도 입력으로 재현했다.

**② 세션 상세 → 추론·속도** · Mac의 [사용량 그리기](../../../../rust/platform/macos/src/native/settings/usage.rs#L37)는 전용 화면이 있을 때 일반 행을 건너뛴다. 그래서 일반 행만 검색하는 기존 검사에 더해 [전용 화면 검사](probes/conversation.rs)를 썼다. 실제 세션 펼치기·상세 명령을 누를 수 있는지 확인하고 [사용량 패널](../../../../rust/apps/desktop/src/engine/view/dashboard/charts.rs#L610)의 행을 읽었다. 기록된 응답 1건에서 Extra High와 Fast가 각 100%였고 화면 공유를 켜면 둘 다 사라졌다. 운영체제의 실제 클릭이나 글자 잘림까지 검사하지는 않았다.

**③ 기기 수집 끄기 → 진단 → 다시 집계** · [추가 검사](probes/monitoring.rs)에서 Codex와 Claude 모두 [상세의 명령](../../../../rust/apps/desktop/src/engine/view.rs#L1225)은 사라졌다. [진단의 명령](../../../../rust/apps/desktop/src/engine/view.rs#L1758)은 남고, [실행부](../../../../rust/apps/desktop/src/engine/jobs.rs#L256)는 즉시 반환한다. 작업이 시작되지 않고 안내 문자열도 그대로였다. 수집을 켜고 다시 호출하면 작업이 시작됐다. **이 관찰이 재현되는 것을 확인한 테스트**이므로 통과가 수정 완료를 뜻하지 않는다.

**④ 서비스 70개 → 한도 행 181개** · [추가 검사](probes/flow.rs)에서 [기존 어댑터 표본](../../../../rust/crates/providers/src/matrix.rs#L663)의 68개 결과와 Codex 60%·Claude 35%를 합쳤다. 한 번에 하나씩 선택·등록·필요시 유료 확인 명령을 가상의 응답에만 적용했다. 같은 한도 ID·순서·표시값을 앱 내부 목록과 노치 카드, 상세 화면 모델에서 추적했다. 실제 추가 시트의 클릭은 Mac이 [별도 목록을 그리므로](../../../../rust/platform/macos/src/native/settings.rs#L1075) 이 검사만으로 확정하지 않았다. 실제 네이티브 목록은 [별도 화면 비교](../ui.md)를 따른다.

- [측정표](readings.csv)는 어떤 행이 공유 중 가려졌고 어떤 행이 추가 한도를 꺼도 남는지 표시한다. 공유 중에는 ID까지 [순번으로 바뀌므로](../../../../rust/apps/desktop/src/engine/view/notch.rs#L103) 같은 순번과 길이를 확인했다. 공유 상태와 부가 한도 숨김은 각각 기본 상태에서 따로 적용했다.
- 부가 한도 표시를 끄면 181행에서 70행으로 줄었다. 공유 모드에서는 181행 중 64행의 수치가 `—`였다. 공유 모드 진입 시 진행 중 작업 취소와 계정 창 닫힘은 이 숫자 검사의 대상이 아니며 [별도 전환 테스트](../../../../rust/apps/desktop/src/engine/tests/transitions.rs)가 있다.
- 표본 한도의 리셋 날짜는 고정이고 검사 시각은 실제다. 이번 실행은 47개 확인됨·23개 오래됨이었다. 시점별 상태는 재실행할 때 달라질 수 있다. 실제 단위·통화·계정 종류의 모든 조합 또는 서비스별 외부 접속 성공률을 나타내지 않는다.

**⑤ 합성 앱 발행 → 배포 번들의 CLI** · [두 서비스 발행](probes/flow.rs#L118)으로 내부 2개와 공유 파일 70개를 확인했다. [격리 CLI 검사](probes/cli.py)는 지정한 파일만 읽도록 했다. 세 명령 각각에서 기본·전체·단일 ID 70개·누락·잘못된 옵션을 호출하고 카탈로그와 진단을 더해 **224회** 실행했다. 세 명령의 JSON에서 활성 제공업체가 차례로 Codex 1,200·Claude 200토큰이었고, 미선택 68개는 disabled였다. Copilot 행 자체를 뺀 파일에서 단일 조회 종료 코드 69, 잘못된 옵션은 64였다. 기존 CLI 설치와 사용자 데이터는 건드리지 않았다.

## 기존 네 문제의 회귀 위험

[처음 보고된 조건](../../macOS-restoration/fixes.md)과 [복원 결과](../../macOS-restoration/results.md#재현-문제-4개)를 나란히 읽었다. 위험은 다음 수정 시 다시 확인해야 할 범위다.

| 번호 | 이번 판단과 근거 | 다음 변경 때 확인할 조건 |
|---|---|---|
| 020 작은 창에서 서비스 상세 | **코드와 기존 AppKit 검사에 근거**. [선택이 바뀌면 위치 초기화](../../../../rust/platform/macos/src/native/settings/navigation.rs#L75)와 [이전 행 복귀](../../../../rust/platform/macos/src/native/settings/navigation.rs#L127)가 있다. [기존 7개×3크기 검사](../../../../rust/platform/macos/src/native/smoke/restoration.rs#L36)는 긴 목록을 직접 만든 것이다. 이번 기능 검사에서 그 21개 AppKit 동작을 재실행하지 않았다. | 실제 추가 시트·검색 목록·개별 제공업체 카드에서 새 상세 y=0, 같은 상세 갱신 후 위치 유지, 뒤로 후 이전 행과 포커스를 확인한다. 추가 전이라 목록에 대응 행이 없을 때 복귀 위치도 정한다. |
| 083 긴 작업 중간 검사 | **재현되지 않음**. [실제 임시 파일](../../../../rust/apps/desktop/src/engine/tests/session_jumps.rs#L390)과 [긴 작업·중단 경계 6개](../../../../rust/crates/runtime/tests/turn_activity.rs#L90)를 재검사했다. 수동·자동 각 5회에서 진행 → 진행 → 완료와 다음 검사 알림 번호가 일치했다. | 여러 번 나눠 읽는 긴 출력·회전·부분 줄·중단·입력 대기·같은 작업 재관찰, 배너 승인 전후에 0회 또는 중복 완료가 없는지 본다. |
| 094 시험 후 이전 | **합성 전환에서 재현되지 않음**. [활성 이력과의 교환](../../../../rust/apps/desktop/src/engine/tests/switch.rs#L34)에서 1,200을 유지한 채 비교·취소, 1,577과 324로 전환, 중단·재시작·복귀를 확인했다. [동시 작성과 보관본](../../../../rust/crates/migration/tests/exchange.rs#L87)도 재검사했다. | 0개 서비스·빈 폴더·수집 후 전부 해제, 공유 보호·진행 중 작업이 끝난 뒤 재진입, 공간 부족·미완료 발행·보관본 삭제 기준을 확인한다. 실제 설치 전환은 별도다. |
| 105 오래 쉰 원본 | **재현되지 않음**. [시각 검사](../../../../rust/crates/runtime/tests/source_clock.rs#L25)에서 성공 299·300초는 최신, 301초는 오래됨이었다. [데스크톱 결과 수락](../../../../rust/apps/desktop/src/engine/tests/source_clock.rs#L8)과 [위젯의 경과 판정](../../../../rust/platform/apple-bridge/src/widget/tests.rs#L107)도 확인했다. | 재발행·재시작으로 최신 시각이 연장되지 않아야 한다. 프로필 변경·실패·취소·자정 뒤의 앱, 위젯, CLI와 폰이 마지막 성공을 기준으로 일치하는지 본다. |

### 작업 관찰 시각

[임시 로그 관찰 30건](timings.csv)의 중앙값이다. 파일 쓰기를 끝낸 다음 엔진에 작업 상태가 도착할 때까지의 시간이며 프레임 시간이나 운영체제 배너 도달 시각은 포함하지 않는다. 수동은 한도 새로고침 정책이고 작업 감시는 이 시험에서 계속 켜져 있었다.

| 모드 | 시작 | 8KiB × 80 출력 후 검사 | 완료 | 파일 신호가 관찰된 검사 |
|---|---:|---:|---:|---:|
| 수동 5회 | 214.39ms | 224.52ms | 210.37ms | 15 / 15 |
| 자동 5회 | 222.86ms | 497.04ms | 211.65ms | 10 / 15 |

자동 모드에서 중간 출력 뒤 5회는 파일 신호 없이 처리됐다. 시작·완료의 시간 차이가 작아도 신호가 없는 경우까지 200ms 이내를 보장할 수 없다. 표본 5회는 보장값이나 평균 체감 성능으로 사용하기에 작다.

## 다시 확인할 때

로컬에 준비된 Rust 의존성과 macOS가 필요하다. 저장소 루트에서 다음 명령을 실행한다. [재현 도구](recheck.py)는 임시 소스 사본, 가상 홈, 별도 빌드 출력과 오프라인 Cargo를 사용한다. 제품의 테스트 파일은 변경하지 않는다. 출력 대상은 새 폴더여야 한다. 지정한 번들이 없으면 마지막 줄의 `--app` 옵션을 빼서 소스와 모델만 확인할 수 있다. 번들 검사에는 표에 적은 CLI 해시를 확인한다.

```sh
scratch=$(mktemp -d)
python3 -B Documentation/RustRewrite/macOS-recheck/features/recheck.py \
  "$scratch/result" \
  --app ".build/rust-rewrite/mac-preview-xvhtddje/CodeRim Preview.app"
```

출력 폴더의 `tests.tsv`, `readings.csv`, `timings.csv`와 개별 검사 로그를 검토한다. 새 임시 사본에서 이 명령을 다시 실행해 테스트 목록과 한도 측정 CSV가 바이트까지 같은 것을 확인했다. 표의 시간은 첫 측정값이다. 기록한 478개와 181행·64개 가림은 **이 비교 시점의 기준값**이므로 테스트나 어댑터 표본이 바뀌면 새 조건을 먼저 해석해야 한다. 창·배너·탭·위젯·기기나 외부 로그인 검증은 이 명령의 범위 밖이다.

## 수치가 멈춘 뒤의 반올림

[12개 경계값](percent.csv)은 [재현 코드](percent.py)가 Swift의 [표시 형식](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchUsageModel.swift#L31)·[모드](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchPercentageMode.swift#L17)와 Rust의 [링 숫자 형식](../../../../rust/platform/macos/src/layout.rs#L42)을 원본에서 읽어 직접 컴파일한 결과다. 두 구현이 필요로 하는 레코드에는 한도 비율만 넣었다. 실제 서버나 그림을 쓰지 않는다. Rust [화면 그리기](../../../../rust/platform/macos/src/native/notch/scene.rs#L536)도 마지막 값에 같은 정수 형식을 적용한다.

| 입력 사용률 | Swift 링 사용 / 잔여 | Rust 링 사용 / 잔여 | 판독 |
|---|---|---|---|
| 0.04% | <0.1% / >99.9% | 0% / 100% | 작은 양이 실제 0으로 보인다. |
| 0.4% | 0.4% / 99.6% | 0% / 100% | 동작을 줄이거나 전환이 끝나도 남는 차이다. |
| 12.5% | 13% / 87% | 12% / 88% | 정확히 절반에서 정수 반올림 규칙이 다르다. |
| 99.6% | 100% / 0.4% | 100% / 0% | Swift도 사용률 모드의 링은 100%다. Swift 카드에는 99.6% 사용·0.4% 남음이 보인다. |

`python3 -B Documentation/RustRewrite/macOS-recheck/features/percent.py`로 표준 출력에서 비교할 수 있다. 반올림은 사용자에게 보이는 값이다. 경고가 같은 시점에 발생했다는 증거로 해석하지 않는다.

별도로 [서비스별 측정](readings.csv)에서 잔여율 설정을 켠 결과 34개 서비스의 56행에서 카드 문구가 바뀌었다. 181행 중 백분율이 있는 행은 88개였다. 그중 32행은 원래 표시 문자열 등이 유지됐다. [모든 카드의 막대 입력](probes/flow.rs#L65)은 그대로였다. [그리기 코드](../../../../rust/platform/macos/src/native/notch/card.rs#L263)는 항상 사용률을 쓴다. 예를 들어 Codex 60% 사용 표본에서 텍스트가 ‘40% 남음’으로 바뀌어도 막대는 60%를 가리킨다. 시각적으로 다른 의미를 혼동할 수 있으므로 막대 옆에 사용과 잔여를 함께 쓰거나 채움 기준을 명시하는 게 좋다.
