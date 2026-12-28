# R2 사용량 탐색과 R4 서비스·계정

[구현 계획](../interface.md) · [기능 목록](../coverage.md) · [67쌍 전후 비교](ui.md) · [한도 181행](ui/readings.tsv) · [실환경 확인](../verification.md#r8)

2026년 12월 28일 UTC, macOS arm64에서 임시 홈과 합성 기록으로 검사했다. 실제 계정, 사용자 설정, 기존 Swift 앱과 과거 비교 자료는 변경하지 않았다.

## 변경 전 재현

변경 전 작업본의 독립 사본에 [회귀 검사](../../../../rust/apps/desktop/src/engine/tests/usage_dashboard/interface.rs) 세 건을 먼저 넣었다. [초기 검사 세 건](ui/checks.txt)은 다음 기대값에서 실패했다. 현재 같은 입력으로 모두 통과한다.

| 조작 | 변경 전 | 현재 |
|---|---|---|
| 개요에서 프로젝트 진입 | 7일을 선택해 10일 전 Pegasus 900토큰이 빠짐 | 30일을 선택해 Orion 1,200과 Pegasus 900을 함께 표시 |
| 세션에서 결과 없는 검색 | 전체 1,950토큰이 0으로 바뀜 | 세션 목록만 비고 1,950 유지. 취소하면 펼친 세션 복원 |
| 같은 검색에서 Codex와 Ollama Local 추가 | 첫 번째 등록 명령이 없어 Codex가 남지 않음 | 2개 등록, 재클릭해도 2개. 검색과 기존 상세 선택 유지 |

## R2

### 창과 입력 · 006–008, 014, 039

[설정 창과 제목 영역](../../../../rust/platform/macos/src/native/settings/sidebar.rs)은 새 창의 외곽을 980×680pt로 놓고 저장된 창이 있으면 복원한 뒤 화면의 유효 영역에 맞춘다. 뒤로 가기와 검색을 제목 영역에 두고 상태는 사이드바와 해당 작업 옆에 표시한다. 기본 폭 216pt에서 본문은 764×628pt다. 외곽 840×560pt에서도 624×508pt를 확보했다. [화면별 높이와 사이드바 위치](ui.md#geometry)를 별도로 기록했다.

- 실제 AppKit 뷰에 합성 드래그를 보내 200·241·260pt로 조절했다. 수동 숨김과 자동 아이콘 모드를 따로 기억한다. 667pt는 아이콘 54pt, 668pt는 기본 사이드바 216pt였다.
- 6개 섹션 × 한영 × 두 테마 × 100·150% × 4개 콘텐츠 크기 192건에서 텍스트 8,734개를 검사했다. 가로 넘침, 툴바 침범, 직접 배치한 텍스트의 높이 부족 0건이다. 추가 48건과 외곽 기준 35건도 통과했다.
- 한국어 조합 중 제출을 막고 편집기와 선택 영역을 유지했다. Escape 한 번에 AppKit이 빈 검색을 두 번 전달해도 원래 페이지로 한 번만 복귀한다. ⌘F는 검색 가능 여부와 시트 상태를 따르고 ⌘R은 전체 갱신 한 건만 보낸다. 보호 중에는 검색, 검색 안내, 민감한 이름과 이력을 비운다. 프로젝트와 세션 양쪽에 공유 중 숨김과 합계 유지 이유를 표시한다.

### 탐색과 합계 · 012, 035–037, 040–042, 044–045, 047–052, 054–056

[탐색 모델](../../../../rust/apps/desktop/src/engine/usage.rs)에서 사용량·프로젝트·세션의 첫 범위와 마지막 선택을 구분했다. 개요의 ‘오늘’과 달력 진입은 그대로다. [프로젝트·세션 목록](../../../../rust/apps/desktop/src/engine/view/dashboard/tables.rs)은 합계와 행을 먼저 두고 분석을 선택해서 펼친다. 동일 표시명에만 짧은 번호를 붙인다.

| 2026-12-28 12시 UTC에 고정한 입력 | 첫 진입 | 이번 달 선택 후 재진입 |
|---|---|---|
| 오늘 Orion 1,200, 10일 전 Pegasus 900, 31일 전 Lyra 100 | 사용량 7일 1,200 | 2,100 |
| 같은 입력 | 프로젝트 30일 2,100, 2행 | 2,100 |
| 같은 입력 | 세션 전체 2,200, 3행 | 2,100 |

- [위치 복원](../../../../rust/platform/macos/src/native/settings/navigation.rs)은 탐색 이력과 검색 시작 시점에 맞춰 스크롤과 초점을 보존한다. 행 순서가 바뀌어도 같은 대상에 복귀한다. 1·32·33·64·65단계, 조회 중 화면에서 결과가 도착한 경우, 대상 만료와 권한 철회를 검사했다. 이전 64단계까지만 보관하고 만료한 경로는 안전한 기본 화면으로 돌아간다. 계정·공개 범위 변경 뒤 이전 검색을 다시 쓰지 않는다.
- [검색 준비](../../../../rust/apps/desktop/src/engine/jobs.rs)에서 현재 권한·언어·시간대와 조회 대상을 고정한다. [목록 인덱스](../../../../rust/apps/desktop/src/engine/usage/list.rs)는 검색에 일치한 세션 위치와 중복 여부만 보관한다. ‘세션만’은 합계 조건을 비워 두며 ‘사용량 전체’에서만 집계를 좁힌다. 색인 전용 대화는 별도 목록에 남는다.
- 56개 중 같은 이름·날짜를 가진 Résumé 51개를 resume으로 검색해 50개와 1개로 나뉘고 49·50·51번째가 겹치지 않았다. 숨긴 프로젝트와 날짜로 찾은 결과는 각각 0건이었다. 합계 355토큰은 유지됐다. 전체 검색에서는 1,950에서 1,200으로 좁혀졌다가 공유 모드에서 1,950으로 복구됐다.
- 기기와 계정 이력의 출처를 구분한다. 미캐시·캐시·출력 비중은 600·400·200 기준 50.0·33.3·16.7%다. 별도로 입력 중 캐시율은 40.0%다. 달력·묶기와 정밀 비용을 유지하고 직전 기간의 이력이 불완전하면 증감을 잠정치로 표시한다. [시간축과 차트 입력](motion.md)과 [오늘 화면](ui/outer/today-840.png)을 함께 확인할 수 있다.

## R4

### 연결 시트와 목록 · 009, 018–026, 069

[연결 명령](../../../../rust/apps/desktop/src/engine/view/provider.rs)과 [시트](../../../../rust/platform/macos/src/native/settings/providers.rs)를 분리했다. 준비된 서비스는 시트를 열어 둔 채 추가한다. 입력이 필요하거나 이미 등록된 서비스는 기존 상세로 이동한다. 등록된 카드에는 첫 조회 중·마지막 성공·실패·재시도를 구분한다. 저장 실패 시 등록되지 않은 상태에서 다시 추가할 수 있다. 유료 확인이 필요한 Azure OpenAI·Doubao·Bedrock은 상세에서 일회 승인을 받는다. 시트의 추가·재시도 경로에는 이 세 서비스의 유료 조회 명령을 두지 않았다. [동의 검사](../../../../rust/apps/desktop/src/engine/tests.rs)에서 Mac과 Windows 프로필 각각 3개 서비스에 대해 승인 한 건당 합성 요청은 한 번씩이었다. 등록·일괄 갱신·재시도·재실행으로 추가된 요청은 0건이었다.

- [AppKit 시트 검사](../../../../rust/platform/macos/src/native/smoke/restoration/picker.rs)는 실제 설정 창에 투명한 시트를 연결했다. 같은 검색에서 두 서비스 추가, 중복 입력, 연속 두 번의 저장 실패와 재시도, Return과 시트가 열린 동안의 단축키를 확인했다. UI 상태는 합성 응답을 주입했고 저장·조회 실패 및 무효가 된 재시도 처리는 별도 엔진 검사에서 확인했다.
- IBM Bob, Bedrock, Azure OpenAI, Doubao, OpenRouter, Groq, Antigravity를 464×380·872×604·980×680pt에서 검사했다. 목록 21건, 시트 검색 후 카드 21건, 기존 등록 카드 3건이다. 새 상세는 y=0, 동일 상세 갱신과 뒤로 가기에서 스크롤·검색·초점을 복원했다. 노치 설정의 Ollama Cloud는 같은 편집기를 열고 시작 섹션을 기억한다.
- [순서 검사](../../../../rust/platform/macos/src/native/smoke/restoration/reorder.rs)에서 양방향 드래그·화살표·Space와 계정 메뉴의 순서를 대조했다. 필터에서 보이지 않는 항목의 자리는 바뀌지 않는다.
- 한영 각각 68개 서비스의 144개 입력과 16개 보고 파일 안내를 대조했다. 보고 파일은 지원 형식·출처와 이번 실행에서 확인 가능한 마지막 읽은 시각을 표시한다. Copilot·Antigravity·Gemini CLI는 합성 OAuth 등록 정보가 있을 때 로그인 경로를 보이고 공유 중에는 감춘다. 브라우저 세션을 수집하지 않는다.
- 디버그 실행에서만 8개 SVG를 찾지 못한 문제를 발견했다. [로고 로더](../../../../rust/platform/macos/src/native/brand.rs)가 패키지 조립과 같은 순서로 저장소 내부의 두 리소스 폴더를 확인하도록 맞췄다. AppKit에서 70개 서비스의 아이콘을 모두 판독했다.

### 계정과 한도 · 027–034, 037–038

[계정 창](../../../../rust/platform/macos/src/native/settings/accounts.rs)은 기본 로그인·현재 감시·한도 열람 대상을 나눈다. 500×300과 560×400pt에서 0·1·12개, 같은 이름의 다른 조직, 열기·닫기·공유 전환을 검사했다. 마지막 계정에서 Tab으로 고정된 완료 버튼에 도달했다. [계정 전환 검사](../../../../rust/apps/desktop/src/engine/tests/account_switch.rs)에서는 열람 전용 조회와 기본 로그인 변경을 구분하며 이전 로그인·종료·취소 이후의 응답을 폐기한다. 다른 조직의 Codex 한도 99%를 열람한 뒤 선택 화면·감시 대상·이력 동의·설정·위젯 리비전·외부 발행용 파일은 바뀌지 않았고 알림도 없었다. Claude Code 상태 줄 해제·감시 중단·기록 삭제는 별도 동작이다.

[한도 모델](../../../../rust/apps/desktop/src/engine/view/limits.rs)은 대표 70행, 추가 64행, 잔액 26행, 지출 21행으로 구분한다. 전역 추가 한도를 끄면 접힌 수를 표시하며 현재 카드만 임시로 펼칠 수 있다. 공유 중에는 임시 펼치기를 막는다. 사용·남음과 잔량 막대의 기준을 함께 표시한다. Codex는 60% 사용·40% 남음, Claude는 35% 사용·65% 남음이었다. 값이 없을 때 빈 막대나 0%를 그리지 않는다. 마지막 성공이 있으면 시각과 재시도 경로를 유지한다.

| 합성 한도 상태 | 전체 행 | 숫자 숨김 | 나머지 행 | 숨김 영향 서비스 | 표시 행 전부 숨김 |
|---|---:|---:|---:|---:|---:|
| 기본 | 181 | 0 | 181 | 0 | 0 |
| 추가 한도 끔 | 70 | 0 | 70 | 0 | 0 |
| 공유 켬 | 181 | 64 | 117 | 35 | 8 |
| 추가 한도 끔 + 공유 켬 | 70 | 11 | 59 | 11 | 11 |

[70개 서비스 검사](../../../../rust/apps/desktop/src/engine/flow/limits.rs)는 각 언어에서 네 상태를 직접 렌더링하고 카드·상세 모델의 순서와 표시 문구, 공유 중 그룹·식별자·값·계정 제거를 대조한다. [행별 결과](ui/readings.tsv)는 합성 **공개** 상태의 한영 문구와 공유 시 가림 여부다. [기존 기준](../../macOS-recheck/features/readings.csv)의 측정 ID·순서·대표 유지·숨김 181행이 일치했다. 추가 한도를 끄면 111행이 접힌다. 두 옵션을 같이 적용했을 때도 예상한 11개 가림을 실측했다.

## 다시 검사하기

저장소 루트에서 실행한다. 임시 폴더에 테스트 전용 홈과 빌드 결과를 두고 Cargo와 Rustup의 기존 도구 경로는 유지한다.

```sh
out="$(mktemp -d)"
mkdir -p "$out/home" "$out/fixtures"
probes="$PWD/Documentation/RustRewrite/macOS-port-plan/results/probes"
(
  set -e
  export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}" RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
  export HOME="$out/home" CARGO_TARGET_DIR="$out/target" TZ=UTC
  cd rust
  cargo test --locked -p coderim-desktop -- --test-threads=4
  cargo clippy --locked -p coderim-desktop -p coderim-macos --all-targets -- -D warnings
  cargo run --locked -p coderim-desktop -- --self-test
  CODERIM_MACOS_TEST_CAPTURE_DIR="$out/captures" \
    cargo run --locked -p coderim-desktop -- --self-test-layout "$out/layout"
  CODERIM_CATALOG_FIXTURE_DIR="$out/fixtures" \
    cargo test --locked -p coderim-providers --lib -- matrix::desktop_catalog_projections --exact
  cargo run --locked -p coderim-desktop -- --self-test-catalog "$out/catalog" "$out/fixtures/macos.json"
  python3 -B "$probes/ui_readings.py" "$out/catalog/limit-kinds.json" "$out/readings.tsv"
)
```

이 검사 시점에 데스크톱 단위 검사 171건, 두 패키지의 Clippy, AppKit 자체 검사와 레이아웃 검사가 통과했다. 카탈로그 검사는 308개 실제 AppKit 버튼 동작·7개 차트 막대·12개 수치 행 검사를 포함한다. 같은 검사를 전체 작업 공간 합계에 다시 더하지 않는다.

## 남은 실환경 판정

서비스 70개의 화면 모델과 합성 이벤트를 확인했다. 실제 70개 계정의 인증·유료 호출·키체인 읽기나 실사용자의 기본 로그인 변경은 수행하지 않았다. 승인된 정보만으로 Claude Desktop 로그인을 판별할 수 없어 별도 로그인 안내를 사용한다. 실제 불일치 경고와 앱 열기는 독립적으로 확인할 수 있는 계정 정보가 필요하다. 실제 한글 입력기·VoiceOver 낭독·모니터 분리·다른 macOS 버전의 결과도 [실환경 검사](../verification.md#r8)에 남긴다.
