# CodeRim macOS 화면 재비교

**Swift 2.1.41과 Rust Preview 2.1.41-rust.1** · 2026-12-28 UTC · [비교 그림 67쌍](ui/index.html) · [창 치수 255건](ui/measurements.tsv) · [빌드 식별 정보](ui/provenance.json) · [보고서 목차](README.md)

가장 먼저 고칠 곳은 **개요에서 프로젝트와 세션을 여는 경로**다. 오늘 1,200토큰과 10일 전 900토큰을 넣으면 두 앱 모두 이번 달 합계로 2.1K를 표시한다. 같은 프로젝트 버튼을 누르면 Swift는 두 프로젝트를 바로 보여 주고 Rust는 7일 합계 1,200과 그래프를 먼저 보여 준다. 30일로 바꾸고 아래로 내리면 Rust에도 두 프로젝트가 있다. 이전 기록이 빠졌다고 오해할 수 있는 조합이다.

7일 분석의 구성 비율, 두 제공업체의 순서와 한도, 개요의 기간별 합계는 같은 입력에서 잘 맞았다. **한국어 안내, 작은 창 대응, 계정 한도만 조회하는 동작, 소수점 여섯 자리 비용 표시와 제공업체 정렬 대안**은 유지할 가치가 크다.

| 순서 | 사용자가 겪는 차이 | 다음 변경과 확인 기준 |
|---|---|---|
| P1 | [프로젝트](ui/two-projects.png)와 [세션](ui/two-sessions.png)의 기본 기간이 짧고 목록이 첫 화면 아래에 있다. | 프로젝트 30일, 세션 전체, 사용량 7일로 진입한다. 980×680pt 외곽에서 첫 두 행이 스크롤 없이 보여야 한다. |
| P1 | [840×560pt 개요](ui/frame-overview.png)에서 세 이동 버튼이 모두 사라져 보인다. [오늘 상세](ui/frame-today.png)는 비용 그래프 84pt 중 16pt만 보인다. | 창 외곽을 기준으로 중복 제목을 덜어내고 상태 줄을 압축한다. 개요의 세 버튼과 오늘의 두 그래프 및 시간축을 각 첫 화면에서 확인한다. |
| P1 | [제공업체 추가](ui/picker.png)에서 +가 상세 이동으로 이어진다. [이미 추가한 항목](ui/codex-search.png)은 해당 카드에서 설정을 열 수 없다. | 같은 시트에서 여러 개를 추가하고 완료할 수 있어야 한다. 설정이 필요한 경우 해당 화면으로 넘어갈 이유를 먼저 알려 준다. |
| P2 | [검색](ui/no-result.png)이 총량도 바꾼다. [화면 공유 모드](ui/privacy-list.png)에서 숨긴 행을 검색 결과 없음으로 안내한다. | 검색 범위를 드러내고, 기록 없음·검색 불일치·공유 중 숨김·읽기 실패를 구분한다. 검색 불가 상태에서는 ⌘F 안내도 숨긴다. |
| P2 | [첫 실행](ui/onboarding.png)의 `Back`과 `Change`, [진단](ui/diagnostics.png)의 `Change`가 동작을 설명하지 못한다. | 제공업체 선택·새로 시작·열기·설치처럼 동작별로 명명한다. 계정과 제공업체 상세에서는 현재 대상과 뒤로 가기를 계속 보이게 한다. |
| P2 | [노치](ui/frame-notch.png)의 변·크기 선택 표시가 약하고 미리보기가 아래로 밀린다. | 선택 항목에 체크와 텍스트를 더하고 미리보기를 조절부 옆에 둔다. 한도 알림 초기값 차이를 처음 설정할 때 안내한다. |
| P3 | [분석](ui/usage.png)의 축 간격, 헤더 폭, 요금제 문구, [도구 활동](ui/tools.png)의 선·막대가 다르다. | 같은 기간에는 요약과 상세의 그래프 유형·시간 기준을 예측할 수 있게 한다. 색 외의 구분 단서와 정밀 비용은 유지한다. |

우선순위는 기존 사용자에게 기록과 주요 동작이 바로 보이는지, 별도 복구 동작이 필요한지에 따른 제안이다. 아래 **실측**은 격리 뷰·치수·이미지에서 확인한 결과다. **코드**는 진입·동작 정의를 읽어 판정한 내용이다. **미확인**은 별도 검증이 필요한 항목이다. 제안한 통과 조건은 이번 비교의 개선 목표다.

## 1. 같은 기록으로 따라간 세 경로

### 개요에서 프로젝트와 세션으로

[두 시점의 개요](ui/two-overview.png)에서 시작한다. 왼쪽은 Swift, 오른쪽은 Rust다. 별도로 외곽 크기를 표기하지 않은 그림은 각각 콘텐츠 980×680pt, 영어, 다크 모드, 100%를 썼다. 날짜가 다른 입력 B로 각각 진입 직후의 화면 상태를 구성했다.

[![Swift 프로젝트 기본 30일에 두 행이 보이고 Rust 기본 7일에는 합계 1,200과 그래프가 먼저 보인다](ui/two-projects.png)](ui/two-projects.png)

[![기간을 양쪽 30일로 맞추고 Rust를 맨 아래로 내리면 Orion과 Pegasus가 모두 보인다](ui/projects-end.png)](ui/projects-end.png)

| 개요의 버튼 | Swift 초기 상태 | Rust 초기 상태 | 기간을 맞춘 뒤의 실측 |
|---|---|---|---|
| [Usage](ui/two-usage.png) | 7일, 1,200, 일별 | 오늘, 1,200, 시간별 | [오늘](ui/today.png)의 19시 막대가 양쪽에 있다. 이 표본은 최근 7일에 오늘 한 건만 있다. |
| [Projects](ui/two-projects.png) | 30일, Orion 1,200과 Pegasus 900 | 7일, 1,200 | [같은 30일의 첫 화면](ui/two-projects30.png)에서 Rust 합계가 2,100이 된다. 이름은 문서 y=1,044pt, 1,098pt다. |
| [Sessions](ui/two-sessions.png) | 전체 기간, 검색창 아래 Orion과 Pegasus | 7일, 1,200 | [같은 전체 기간](ui/two-sessionsall.png)과 [Rust 하단](ui/sessions-end.png)에서 합계 2,100과 두 행을 확인했다. 행 이름은 y=1,045pt, 1,099pt다. |

**실측** · Rust의 첫 화면 높이는 588pt다. 같은 30일의 첫 프로젝트 이름은 그 경계보다 456pt, 전체 세션의 첫 이름은 457pt 아래다. 입력 B에서 Swift의 두 목록 문서 높이는 196·244pt, Rust는 1,209·1,210pt였다. 이 수치는 상단 그래프와 선택 분석을 포함한다. 두 번째 세션에는 제목이나 대화문이 없다. Swift는 `Pegasus`, Rust는 `Session 4c48b14687`로 표시했다. [Rust 행 좌표와 접근성 이름](ui/controls.tsv)

**코드** · [Swift 개요 링크](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsOverview.swift#L28)는 [화면별 기간](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuNavigation.swift#L36)을 따르고, [Rust 개요 링크](../../../rust/apps/desktop/src/engine/view/dashboard.rs#L466)는 `usage/open/today`·`projects`·`sessions`로 분기한다. [Rust 진입 처리](../../../rust/apps/desktop/src/engine/usage.rs#L274)는 프로젝트·세션에 [공통 기본 7일](../../../rust/crates/runtime/src/analytics.rs#L48)을 쓴다. 이어 [총량 → 선택 분석 → 표](../../../rust/apps/desktop/src/engine/view/dashboard/charts.rs#L637) 순으로 쌓인다. [세션 이름](../../../rust/apps/desktop/src/engine/view/dashboard/tables.rs#L66)은 활동 목록에 제목이 없으면 키 앞 열 자를 쓴다.

**권고** · 프로젝트·세션 화면은 제목과 제공업체, 기간, 검색, 행부터 배치한다. 그래프와 상세 합계는 목록 뒤에서 펼칠 수 있게 하고, 같은 화면의 마지막 기간과 검색을 복귀 시 복원한다. 제목 없는 세션에서는 공개 가능한 프로젝트명과 날짜를 먼저 보이고, 동명이면 짧은 식별자를 덧붙인다. 이 규칙은 화면 공유 모드에서 적용하지 않는다. 입력 B에서 **기간 변경이나 스크롤 없이 1,200과 900을 함께 찾는 것**이 첫 번째 통과 조건이다.

### 검색과 화면 공유

[![왼쪽의 세션 검색은 프로젝트를 유지하고 오른쪽 전체 사용량 검색은 상단 합계와 프로젝트도 비운다](ui/no-result.png)](ui/no-result.png)

- **실측** · 입력 A의 7일 분석에 `xyznonexistent`를 넣었다. Swift의 [세션 표](ui/sessions.png)는 `No matching chats`가 되고 Orion 프로젝트 1.2K와 Chats 100%가 남는다. Rust에서는 상단 합계부터 `No matching usage`, `Reset filters`가 보이고 아래의 프로젝트와 세션도 함께 비워진다. 그림은 검색창이 보이는 위치를 각각 택했다.
- **코드** · [Swift 세션 검색](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsAnalytics.swift#L220)은 세션 범위다. [Rust 검색](../../../rust/apps/desktop/src/engine/actions.rs#L169)은 사용량 선택 조건을 바꾼다. 상세 화면 밖에서 검색어를 입력하면 개요·한도에서도 분석으로 이동한다. [검색 가능 조건](../../../rust/crates/presentation/src/lib.rs#L486)은 사용량 상세 허용·공유 모드·검토 상태에 따라 달라진다.
- **실측** · [Rust 화면 공유 모드 전후](ui/privacy.png)에서 상단 검색창과 계정명이 숨고, 하단에 파란 눈 아이콘이 켜진다. [520pt 스크롤 후](ui/privacy-list.png)에는 명칭이 숨겨져도 `Search name, ID or date with ⌘F`와 `No matching chats`, `No projects in this period`가 남았다. [세션 안내](../../../rust/apps/desktop/src/engine/view/dashboard/tables.rs#L421)와 [빈 프로젝트 문구](../../../rust/apps/desktop/src/engine/view/dashboard/tables.rs#L222)에 이 상태를 구분하는 문구가 없다.
- **권고** · 검색창에 `사용량 전체`와 `세션만` 범위를 표시하고, 검색 취소 시 이전 탭·기간·스크롤을 복원한다. 공유 중에는 표 본문을 `화면 공유 중에는 세션과 프로젝트를 숨깁니다`로 대체한다. 상단 숫자가 유지되는 이유도 함께 알려 준다. 검색을 허용하지 않는 화면에서는 단축키 안내가 없어야 한다.

## 2. 창 크기를 맞췄을 때 보이는 범위

**실측** · 두 앱은 모두 초기 콘텐츠 크기를 980×680pt로 지정한다. Swift는 `fullSizeContentView` 안에 통합 제목 영역이 들어간다. Rust는 콘텐츠 위에 52pt 제목 영역이 더 붙고, 안쪽에 제목·검색 56pt와 상태 줄 36pt가 남는다. 따라서 같은 `setContentSize`와 같은 창 외곽을 나눠 재야 한다.

| 맞춘 조건 | Swift 외곽 → 제목 아래 | Rust 외곽 → 제목 아래 | Swift / Rust 사용량 본문 폭 × 높이 |
|---|---|---|---|
| [콘텐츠 980×680](ui/usage.png) | 980×680 → 628 | 980×732 → 680 | 764×628 / 764×588 |
| [외곽 980×680](ui/frame-usage.png) | 980×680 → 628 | 980×680 → 628 | 764×628 / 764×536 |
| 콘텐츠 840×560 | 840×560 → 508 | 840×612 → 560 | 624×508 / 624×468 |
| [외곽 840×560](ui/frame-overview.png) | 840×560 → 508 | 840×560 → 508 | 624×508 / 624×416 |
| [Rust 콘텐츠 464×380, 100%](ui/compact-usage.png) | Swift 최소 폭 밖 | 464×432 → 380 | Rust 393×288 |
| [Rust 콘텐츠 464×380, 150%](ui/compact-usage.png) | Swift 최소 폭 밖 | 464×432 → 380 | Rust 393×275.5 |

외곽 높이 680pt에 맞추면 분석 영역이 Swift보다 **92pt, 약 14.6%** 짧다. 높이 560pt에서는 같은 92pt가 **18.1%**다. 464pt 비교는 너비 54pt의 아이콘 막대와 항상 표시하는 스크롤바 17pt를 빼고 남은 폭이다. 150%는 Rust의 내부 글꼴 배율을 직접 지정한 사례다.

[![두 앱 모두 외곽 840×560pt에서 Swift 오늘 상세는 모델까지 보이고 Rust는 아래 비용 표의 첫 부분만 보인다](ui/frame-today.png)](ui/frame-today.png)

- **개요** · Rust의 세 이동 버튼은 문서 y=451~489pt에 있다. 외곽 840×560pt에서는 시작점이 보이는 범위보다 35pt 아래다. 콘텐츠 840×560pt에서도 버튼 아래 21pt가 잘린다. Swift 개요 문서 498pt는 본문 508pt 안에 들어온다.
- **오늘 상세** · Rust의 980pt 폭에서 토큰과 비용 그래프는 문서 y=232~316, 371~455pt다. 840pt 폭에서는 묶음 선택기가 둘째 줄로 가고 그래프가 y=261~345, 400~484pt로 내려간다. 콘텐츠 높이 560pt에서 비용 그래프 아래 16pt와 시간축이 접히고, 외곽 높이 560pt에서는 68pt와 시간축이 접힌다. Swift의 같은 오늘 상세 문서는 494pt다. 아래로 스크롤하면 Rust의 나머지 내용도 볼 수 있다.
- **그 밖의 작은 창** · [제공업체 목록](ui/frame-providers.png)은 양쪽 모두 두 행과 추가 버튼이 보인다. [한도](ui/frame-limits.png)는 Rust가 설정까지 배치해 `Connection settings`와 `View all` 버튼이 y=507pt에 있다. 외곽 840×560pt에서는 두 버튼에 스크롤이 필요하다. [노치](ui/frame-notch.png)는 외곽 980×680pt에서도 첫 화면에 미리보기가 없다.
- **권고** · 창 제목과 본문 제목의 중복을 없애고, 짧은 창에서는 상태 줄을 한 줄짜리 보조 정보로 합친다. 기간·묶음 제어가 두 줄이 되면 그만큼 그래프 위의 설명부터 압축한다. 큰 글자를 쓸 때는 내용을 자르기보다 아래로 흐르게 하고, 주요 동작은 텍스트 배율과 무관하게 키보드로 바로 찾을 수 있어야 한다.

### 문서 길이와 아래로 이동 가능한 거리

입력 A, 기본 콘텐츠, 영어 다크, 100%에서 측정한 **문서 높이 / 끝까지 내려가는 거리**다. 단위는 pt다. Swift 폼에는 툴바 여백이 문서 안에 들어가고, 사용량은 52pt 상단 인셋을 따로 쓴다. Swift 제공업체 상세의 고정 복귀 행 아래 높이는 597pt다. Rust는 짧은 문서도 본문 높이까지 채운다. 화면별 비교에는 오른쪽 수치를 우선한다.

| 화면 | Swift | Rust | 주목할 차이 |
|---|---:|---:|---|
| [일반](ui/general.png) | 903 / 223 | 1,105 / 517 | Rust 새로고침 선택기가 y=644pt에 있다. |
| [사용량 분석](ui/usage.png) | 3,191 / 2,563 | 3,011 / 2,423 | 분석 전체 길이는 Rust가 더 짧다. |
| [제공업체](ui/providers.png) | 306 / 0 | 588 / 0 | 두 행과 추가, Rust의 이전·복구까지 보인다. |
| [노치](ui/notch.png) | 1,577 / 897 | 1,429 / 841 | 미리보기 순서와 정렬이 다르다. |
| [진단](ui/diagnostics.png) | 486 / 0 | 1,861 / 1,273 | Rust가 서비스별 기록 관리까지 담는다. |
| [정보](ui/information.png) | 620 / 0 | 765 / 177 | Rust 업데이트 버튼은 y=707pt다. |
| [Codex 상세](ui/codex.png) | 1,226.5 / 629.5 | 1,535 / 947 | Rust의 모니터링 중단 버튼은 y=1,470pt다. |
| [Claude 상세](ui/claude.png) | 1,120.5 / 523.5 | 1,498 / 910 | Rust는 상태 줄과 모니터링 중단을 따로 둔다. |
| [개요](ui/overview.png) | 498 / 0 | 588 / 0 | 기본 크기에서 이동 버튼이 모두 보인다. |
| [한도](ui/limits.png) | 259 / 0 | 593 / 5 | 끝 여백 5pt 차이다. 버튼은 보인다. |
| [오늘 상세](ui/today.png) | 494 / 0 | 1,319 / 731 | Rust는 모델 아래에도 선택 분석과 목록이 이어진다. |
| 프로젝트 30일 | 145 / 0 | 1,155 / 567 | 프로젝트 한 건 기준이다. |
| 전체 세션 | 193 / 0 | 1,156 / 568 | 세션 한 건 기준이다. |

### 사이드바·툴바·창 복귀

- **실측 및 코드** · [행 치수](ui/sidebar.tsv)와 [행 위치용 독립 레이어](ui/sidebar.png)에서 기본 폭은 둘 다 216pt다. 일반·사용량·제공업체·노치·진단·정보의 순서와 SF Symbols가 같다. Swift는 34pt 간격의 6개 행과 20pt 그라데이션 배지, Rust는 36pt 간격의 202×34pt 클릭 영역과 21pt 단색 배지를 쓴다. Rust 선택 배경은 왼쪽 7pt, 반경 10pt다. **Swift 독립 레이어의 검은 선택 막대는 시스템 합성이 빠진 결과**다. 활성 창의 색상 차이로 판정하지 않았다. [Swift 항목 및 색](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsNavigation.swift#L29) · [배지](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsComponents.swift#L8) · [Rust 행](../../../rust/platform/macos/src/native/settings/sidebar.rs#L140)
- **코드** · Swift의 [분할 보기](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsView.swift#L14)는 너비 200~260pt, 권장 216pt다. [창을 다시 열면](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsWindowController.swift#L31) 두 열을 표시하고 제목을 현재 섹션에 맞춘다. [Rust 창](../../../rust/platform/macos/src/native/settings.rs#L738)은 `CodeRim` 제목과 자체 섹션 제목을 함께 쓴다. [Rust 툴바](../../../rust/platform/macos/src/native/settings/sidebar.rs#L42)는 숨기기·보이기와 좁은 폭의 여섯 섹션 메뉴를 지원한다. 폭은 글꼴 배율에 연동되고 100%에서는 668pt 미만에 54pt로 접힌다. 분할선을 드래그해 폭을 고르는 경로는 확인되지 않았다. 화면 공유 전환은 하단에 별도로 있다.
- **코드** · Swift 최소 콘텐츠는 840×560pt, Rust는 464×380pt다. 창 위치 저장 이름이 각각 `CodexMeterSettingsWindowV2`와 `CodeRim.Preview.Settings`로 분리돼 있다. Swift는 화면과 교차하지 않을 때 중앙으로 보내고, Rust는 보이는 사각형에 맞춰 위치와 크기를 제한한다. Swift는 설정이 열릴 동안 일반 앱으로 전환하고 닫을 때 메뉴 막대 앱으로 돌아간다. Rust는 [메뉴 막대 앱 정책](../../../rust/platform/macos/src/native/mod.rs#L388)에서 [설정 창을 활성화](../../../rust/platform/macos/src/native/settings.rs#L1159)한다. Dock·Space 전환과 실제 창 포커스는 미확인이다.
- **권고** · 제목 영역에 섹션 이름과 툴바 검색을 합치고 본문 제목을 반복하지 않는다. 화면 너비가 충분할 때 사용자가 조정한 폭을 기억한다. 667↔668pt, 840↔980pt, 모니터 분리 후 다시 열기에서 선택·숨김 의도·포커스가 유지되는지 확인한다.

## 3. 시작·메뉴와 공통 설정

### 처음 켰을 때와 다시 열 때

| 지점 | Swift 2.1.41 | Rust Preview |
|---|---|---|
| 첫 실행 | [시작 처리](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/CodeRimApp.swift#L135)가 메뉴 막대와 노치를 준비한다. 설정의 초기 선택은 [사용량](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsNavigation.swift#L7)이다. | [첫 실행, 서비스 없음](../../../rust/apps/desktop/src/engine/mod.rs#L294)이면 일반을 선택하고 [설정 열기](../../../rust/apps/desktop/src/engine/mod.rs#L381)를 요청한다. 이후 서비스가 없으면 제공업체, 있으면 사용량을 초기 선택한다. |
| 메뉴 막대 | [Token Usage… ⌘U, Show Notch 체크, Settings… (`⌘,`), Check for Updates…, Quit ⌘Q](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/StatusItemController.swift#L54) | [Usage… ⌘U, Hide/Show Notch, Refresh ⌘R, 화면 공유 모드, 제공업체, 설정, 업데이트, 종료](../../../rust/platform/macos/src/native/menu.rs#L163). 자동 확인은 가능한 빌드에만 붙는다. |
| 다시 열기 | [창이 없으면 사용량](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/CodeRimApp.swift#L167)을 연다. 설정 메뉴는 기존 선택을 유지할 수 있다. | [창이 없으면 사용량](../../../rust/platform/macos/src/native/mod.rs#L144), 창이 열려 있으면 [현재 검색과 선택을 두고 활성화](../../../rust/platform/macos/src/native/mod.rs#L482)한다. |
| 위젯 경로 | `coderim://usage`, `codexmeter://usage`의 scheme·host를 확인한다. | [`coderim-preview://usage`](../../../rust/platform/macos/src/native/mod.rs#L159)와 정확히 일치할 때만 사용량을 연다. 두 빌드를 함께 둘 수 있는 분리점이다. |

**실측** · [Rust 초기 일반 및 빈 사용량](ui/onboarding.png)에서는 Codex 설정, 제공업체 없이 시작, Swift 기록 이전, 새로 시작이 각각 `Open`, `Back`, `Review`, `Change`로 보인다. [빈 제공업체 화면](ui/nothing.png)에도 이전과 새로 시작이 있다. Swift는 추가할 서비스가 없을 때 첫 행에 모니터링 시작 방법을 설명한다.

**코드와 권고** · [`Start without providers`](../../../rust/apps/desktop/src/engine/view.rs#L568)는 제공업체 섹션을 연다. [공통 버튼명 결정](../../../rust/crates/presentation/src/lib.rs#L179)이 이 이동을 항상 `Back`으로, 일부 명령을 `Change`로 번역한다. 첫 사용자가 화면을 넘기려면 `제공업체 둘러보기` 또는 `나중에 추가`처럼 실제 결과가 보이는 동사를 써야 한다. 이전이 끝난 뒤에는 일반·제공업체·진단에서 같은 세 줄을 반복하는 대신 활성 저장소 한 줄과 진단의 복구 진입점을 남길 수 있다.

### 일반·정보·진단·노치

[![일반 화면에서 Swift의 로그인과 새로고침이 먼저 보이고 Rust는 복구와 언어가 먼저 보인다](ui/general.png)](ui/general.png)

| 화면 | 확인한 차이와 사용자 영향 | 유지·개선 제안 |
|---|---|---|
| [일반 상단](ui/general.png) | Swift는 로그인 상태, 갱신 모드, 자동 업데이트가 먼저다. Rust는 기록 이전·활성 기록·읽기 전용 복구가 약 180pt를 쓰고 언어, 로그인, 업데이트가 뒤따른다. Swift의 승인 대기 분기에는 시스템 설정 열기 버튼, Rust에는 안내 문장이 있다. [Swift 일반](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/GeneralSettingsView.swift#L18) · [Rust 일반](../../../rust/apps/desktop/src/engine/view.rs#L554) | 첫 설정 완료 뒤에는 로그인과 새로고침을 한 화면에 둔다. 승인 대기 시 해당 시스템 설정으로 연결한다. 언어 전환과 수동 갱신 설명은 유지한다. |
| [일반 하단](ui/general-end.png) | Swift는 이름을 바로 편집하고 iPhone 연결 상태·서버 변경 링크를 둔다. Rust는 연결·릴레이 주소·컴퓨터 이름 편집을 독립 행으로 표시한다. 이 표본에서 Swift는 `Test Mac`, Rust는 `Mac`으로 보인다. [Swift 모바일](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/MobileSettingsSection.swift#L30) · [Rust 연결](../../../rust/apps/desktop/src/engine/mobile.rs) · [QR 시트](../../../rust/platform/macos/src/native/effects.rs#L201) | Rust의 동작 줄이기, 화면 공유, 숨기는 항목 설명은 유용하다. 연결 전과 후에 현재 표시 이름과 연결 상태가 어디서 바뀌는지 한곳에 보여 준다. QR·재연결은 코드만 확인했다. |
| [정보](ui/information.png) | Swift는 버전·빌드·업데이트·프로젝트 링크가 한 화면이다. Rust는 빌드와 아키텍처, 가격 목록 버전, 출처·라이선스·독립 프로젝트 설명을 추가한다. `Project` 옆 동사가 `Change`이고 업데이트가 아래로 내려갔다. [Swift 정보](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/AboutSettingsView.swift) · [Rust 정보](../../../rust/apps/desktop/src/engine/view.rs#L1810) | `GitHub 열기`로 명명하고 채널·업데이트를 버전 옆으로 옮긴다. 패키지는 자동 업데이트 피드가 설정되지 않아 수동 확인 경로를 표시한다. 실제 업데이트 요청은 수행하지 않았다. |
| [진단](ui/diagnostics.png) | Swift는 위젯 추가 방법, CLI 설치, 로그에서 제외할 항목과 Codex 한도 출처를 한 화면에 둔다. Rust는 최근 128건의 진단 보관 안내, 공유 시 중단, 출처·내보내기 시각·서비스별 기기 기록과 재집계를 추가한다. 로그 폴더와 CLI 설치 모두 `Change`다. [Swift 진단](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/AdvancedSettingsView.swift#L10) · [Rust 진단](../../../rust/apps/desktop/src/engine/view.rs#L1646) | 첫 화면에 `로그 폴더 열기`, `CLI 설치`, 위젯 찾는 방법을 둔다. 서비스별 경로·재집계·삭제는 서비스 이름 아래에 접어 두고, 삭제 범위를 버튼과 확인 창에 함께 표시한다. |
| [노치 상단](ui/notch.png) | Swift는 표시 여부, 동작·위치, 외관 순이다. Rust는 4개 변과 3개 크기, 중앙 이동부터 보여 준다. 미리보기는 문서 x=20, y=555, 290×66pt라 기본 본문에서 33pt만 보인다. Swift는 우측에 세 링이 온전히 보인다. [Swift 노치](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/NotchSettingsView.swift) · [Rust 선택 버튼](../../../rust/platform/macos/src/native/settings.rs#L351) | 미리보기를 변·크기 바로 아래에 배치하고 선택에 체크를 더한다. 다크 비활성 캡처의 버튼 바탕은 선택 `#3A3A3A`, 비선택 `#303030`였다. 활성·고대비 모드의 판정은 별도다. |
| [노치 하단](ui/notch-end.png) | Swift에는 80%·100% 한도 설명, 하위 에이전트 소리, Ollama 키 입력이 있다. Rust는 작업 배너·완료와 입력 요청 소리·대화 토큰·경과 시간을 나누고 Ollama를 제공업체로 연결한다. [Swift 기본값](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/AppPreferences.swift#L24)은 한도 알림 켬, [Rust 기본값](../../../rust/crates/runtime/src/settings.rs#L157)은 끔이다. | 서비스 설정과 알림 표시를 분리한 구조를 유지한다. 최초 설정·이전 시 알림의 현재 상태, 임계값과 개별 음소거 방법을 보여 준다. 비교 캡처에서는 두 앱을 모두 켬으로 맞췄다. |

비활성 버튼 바탕은 2배 원본의 콘텐츠 좌표 (250,110), (435,110), (625,110), (799,110)에서 sRGB로 읽었다. 크기 행은 (250,179), (495,179), (725,179)로 다시 확인했다. 텍스트나 초점 테두리의 명암비 측정값은 아니다.

## 4. 제공업체 목록·상세·시트·계정

### 목록에서 상세로

[![Swift와 Rust의 Codex 및 Claude Code 목록에서 상태 문구와 이동 화살표에 차이가 있다](ui/providers.png)](ui/providers.png)

**실측** · 두 앱 모두 70개 카탈로그 중 Codex와 Claude Code를 이 순서로 추가했다. 목록에 표시한 5시간 **사용률**은 60%, 35%다. 두 행에는 손잡이, 로고, 벨, 상세, 제거와 아래 추가 버튼이 있다. Swift의 Claude 행은 계정과 합성 플랜을 함께 보여 준다. Rust는 `35% used · 5h`로 줄이고 위·아래 화살표를 넣었다.

- Swift 공통 폼의 카드 여백은 18pt, 행 안쪽은 14pt, 본문 시작은 32pt, 카드 반경은 14pt다. Rust 제공업체 카드는 문서 x=20, y=39, 724×146pt다. 두 제목은 x=94, y=50·98pt, 로고 28pt, 벨 26×26pt, 상세 64.5×26pt, 이동 24×26pt, 제거 27×26pt다. [Swift 공통 치수](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsComponents.swift#L70) · [Rust 목록](../../../rust/platform/macos/src/native/settings/providers.rs#L98)
- [Rust 목록 검색](ui/provider-search.png)은 아직 추가하지 않은 AWS Bedrock도 찾고 비용 주의를 먼저 보여 준다. [Swift 목록](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProvidersSettingsView.swift#L104)은 추가한 항목에서 시작하고 검색은 추가 시트에서 한다. Rust의 상단 검색을 유지하면서 `추가한 항목`과 `추가할 수 있는 항목`을 구분하면 검색 결과가 이미 모니터링 중인지 판단하기 쉽다.
- [Codex 상세](ui/codex.png)에서 Swift는 계정 작업을 사용량 화면으로 안내한다. Rust는 바로 `Manage`와 기기 사용량 수집을 제공한다. [Claude 상세](ui/claude.png)에서 Swift는 연결된 계정·플랜·한도와 붉은 `Disconnect`를 상단에 둔다. Rust의 `Default login`은 어느 플랜을 보고 있는지 나타내지 않는다. 한도 표시, 추가 한도 및 알림 음소거의 개별 조절은 유지할 가치가 있다.
- [Claude 상세 맨 아래](ui/claude-end.png)에서 Rust의 상태 줄 해제 버튼은 y=1,070pt, 모니터링 중단 버튼은 y=1,433pt다. 두 버튼 글자가 모두 `Disconnect`라 주변 제목을 읽어야 한다. Swift는 [All Providers를 스크롤 밖에 고정](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProvidersSettingsView.swift#L79)한다. Rust의 [복귀 버튼](../../../rust/platform/macos/src/native/settings/detail.rs#L5)은 문서 첫머리에 있어 맨 아래에서 보이지 않는다.
- **권고** · 상단에는 계정과 요금제를 한 줄로 요약하고 공유 모드에서는 숨긴다. 본문이 길어질 때 제공업체 이름과 목록 복귀를 헤더에 남긴다. 상태 줄 해제는 `상태 줄 해제`, 감시 중단은 `모니터링 중단`으로 구별하고 이력 유지 여부를 바로 붙인다. 계정 관리와 수집을 제공업체 상세에서 바로 조작하는 경로는 유지한다.

### 70개 중 추가하거나 다시 설정할 때

[![600×520pt 추가 시트에서 Swift의 개별 추가 버튼과 합계, Rust의 두 열 카드 및 설정 안내를 비교한다](ui/picker.png)](ui/picker.png)

| 입력·행동 | Swift | Rust Preview |
|---|---|---|
| 빈 검색, 600×520pt | 2열, 완전한 카드 4개. 목록 높이 322.5pt, 문서 5,174pt. 아래에 `2 added`와 Done | 2열, 완전한 카드 8개. 목록 420pt, 문서 3,391pt. 위에 Done, 카드 전체가 대상이다. |
| [aws](ui/aws.png) | Bedrock 1개, 설명 끝 생략, `Add` | Bedrock 1개, 지역·키·비용 발생 가능성을 먼저 알린다. |
| [codex](ui/codex-search.png) | `CodexBar`가 설명에 든 ClinePass와 Codex 2개다. Codex에 `Settings…`가 보인다. | Codex 1개, 체크 표시와 비활성 카드다. 추가한 항목에서 설정으로 가려면 시트를 닫고 목록을 찾아야 한다. |
| [xyznonexistent](ui/none.png) | 검색어와 철자 확인 또는 다른 검색을 제안한다. | `No matching providers.` 한 줄이다. |
| [작은 창](ui/picker-small.png) | [기본 프레임](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProviderPickerView.swift#L83) 600×520pt | 창 콘텐츠 464×380pt에서 시트는 440×362pt, 한 열과 높이 262pt의 목록이다. |
| Return·Escape | Done이 기본 동작, Escape로 닫기 | 첫 미추가 카드에 Return, Done에 Escape를 할당한다. 실제 검색 필드가 편집 중일 때의 전달 순서는 미확인이다. |

**코드** · [Swift 검색·정렬](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProviderPickerView.swift#L18)은 이름과 설명을 검색하고 최초 추가된 집합을 기억한다. [추가·취소·재시도·설정](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProvidersSettingsView.swift#L49)을 시트에 연결한다. 키가 필요한 제공업체 등은 시트를 닫고 상세로 넘어가는 예외가 있다. [Rust 검색](../../../rust/platform/macos/src/native/settings/providers.rs#L455)은 ID·이름·한영 안내·별칭을 지원한다. 가용 폭이 552pt 미만이거나 배율이 1.2를 넘으면 한 열이다. [Rust 카드](../../../rust/platform/macos/src/native/settings/providers.rs#L560)는 `SelectProvider`를 보내며, [시트를 닫고](../../../rust/platform/macos/src/native/mod.rs#L518) [상세 대상을 선택](../../../rust/apps/desktop/src/engine/actions.rs#L160)한다. 이 선택 자체는 연결을 시작하지 않는다.

**권고** · Rust의 정보 밀도와 비용·연결 가이드는 남긴다. 간단한 추가는 체크·진행 중·실패·다시 시도를 같은 위치에서 처리하고, 별도 안내가 필요하면 `설정 계속…`을 쓴다. 이미 추가한 카드는 `설정…`으로 바꾼다. 검색 중에 두 서비스를 추가한 뒤 검색어, 스크롤, 포커스, 추가 개수가 보존되는지 검사한다. [시트 실측](ui/sheets.tsv)

### 계정 창

[![워크스페이스 12개를 넣은 최소 크기 계정 창에서 왼쪽은 두 번째 식별자 일부가 접히고 오른쪽은 두 행과 작업이 보인다](ui/accounts-500.png)](ui/accounts-500.png)

- **실측** · [빈 계정 560×400](ui/account.png)과 [500×300](ui/account-small.png) 모두 아래 작업이 보인다. Swift에는 저장한 계정 없음, 현재 계정 저장·계정 추가·Codex 열기와 전환 시 재시작 주의가 있다. Rust에는 활성 프로필 `Default login`, 한도만 볼 때 감시 프로필 유지 안내, 기본 로그인 저장·계정 추가·폴더·완료가 있다. 바로 `Open Codex`를 여는 하단 버튼은 보이지 않는다.
- **실측** · [워크스페이스 12개, 560×400](ui/accounts-560.png)에서 두 앱 모두 세 행의 조작이 보인다. [최소 크기](ui/accounts-500.png)에서는 Swift의 목록 높이가 101.5pt라 두 번째 워크스페이스 식별자 일부가 가려진다. Rust는 두 작업 행까지 보인다. 이 두 그림의 Rust 쪽은 [같은 릴리스의 패키지 시험 목록](../../../rust/platform/macos/src/native/smoke/restoration.rs#L237)이다. 두 측정 모두 동일한 표시 이름과 순번을 사용했다.
- **코드와 권고** · [Swift 전환](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Accounts/CodexAccountsView.swift#L88)은 확인과 제거를 분리한다. [Rust 창](../../../rust/platform/macos/src/native/settings/accounts.rs#L283)은 새 CLI, 기본 로그인, 한도 조회, 감시, 제거로 나눈다. 계정을 바꾸지 않고 한도를 보는 흐름과 행마다 워크스페이스 이름을 넣는 접근성 레이블은 유지한다. 현재 기본 로그인과 현재 감시 대상을 글자 배지로 구별하고, 12번째 행까지 Tab으로 이동한 뒤 하단 저장·완료로 복귀하는 것을 통과 조건으로 삼는다. 실제 로그인·전환·삭제는 수행하지 않았다.

## 5. 사용량 탭·그래프·탐색

### 공통 헤더와 개요

[![7일 분석에서 두 앱의 누적 막대와 범례를 비교한다](ui/usage.png)](ui/usage.png)

- **실측 및 코드** · 두 앱 모두 사용량 분석이 기본이며 개요 → 사용량 분석 → 제공업체 한도 순이다. [Swift 헤더](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L171)는 [142×34pt 전환기](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/UsageProviderSwitcher.swift#L60)·계정·전환·새로고침을 놓고 탭에 2pt 밑줄을 표시한다. [Rust 헤더](../../../rust/platform/macos/src/native/settings/usage/dashboard/controls.rs#L54)에서 전환기는 158.5×34pt, 전환은 70.5×34pt, 새로고침은 34×34pt였다. 분석 탭 클릭 범위는 129×36pt, 파란 밑줄은 121×2pt다.
- **코드** · Swift의 팝오버는 폭 272pt, 행 40pt와 간격 4pt, 여섯 항목을 넘으면 검색이다. Rust는 [최소 메뉴 폭 272pt의 NSPopUpButton](../../../rust/platform/macos/src/native/settings/usage/dashboard/controls.rs#L8)을 쓴다. 시험한 서비스는 두 개다. [Swift 선택 목록](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L870)과 [Rust 공급 대상](../../../rust/apps/desktop/src/engine/view/dashboard.rs#L118) 모두 로컬 분석 대상은 Codex와 사용 가능한 Claude로 한정한다. 70개 추가 카탈로그와 쓰임이 다르다.
- **실측** · [개요](ui/overview.png)에서 오늘 1.2K, 입력 1K, 그중 캐시 400, 출력 200과 주·월·누적 순서가 일치한다. Swift의 `~$0.0092`와 Rust의 `USD 0.009200`도 같다. Rust의 오늘 이동, 마지막 조회와 마지막 이벤트 시각 분리, 계정 이력 연결 진입은 유용하다. [두 날짜를 넣은 개요](ui/two-overview.png)는 이번 주 1.2K, 이번 달·누적 2.1K다. [이번 주](ui/two-week.png)는 Swift가 요약과 구성 숫자, Rust가 토큰·비용 추이까지 보여 준다.
- **실측과 권고** · [Claude 분석](ui/claude-usage.png)에서 Swift는 `Claude account`와 플랜을, Rust는 `Default account`를 붙인다. Rust의 계정명은 [기본 계정·저장한 프로필](../../../rust/apps/desktop/src/engine/view/dashboard.rs#L127) 두 표현으로 구분된다. [오늘 상세](ui/today.png)에 내려가면 Swift는 오른쪽에 `Codex`를 남기지만 Rust는 큰 `Usage` 아래에 `Usage`를 다시 쓴다. 상세 제목에 제공업체·기간·계정 별칭을 넣고 화면 공유 때는 식별자만 가린다.

### 그래프를 수치로 대조한 결과

**실측** · 2배 영어 다크 원본에서 첫 그래프의 채도가 높은 막대 영역을 읽었다. 좌표 원점은 자르기 전 **전체 콘텐츠 뷰의 왼쪽 위**다. 그림 머리글과 여백은 제외했다. 막대 경계는 반 개방 구간이며 안티앨리어싱에 따라 약 0.5pt가 달라질 수 있다.

| 항목 | Swift | Rust Preview |
|---|---|---|
| 7일 분석의 오늘 막대 | x=866~917, 폭 51, y=335.5~473 | x=871~918.5, 폭 47.5, y=334~473 |
| 외곽 980×680에서 막대 하단 | 외곽 y=473 | 외곽 y=525. 제목부 52pt가 위에 있다. |
| 7일 가로축 | 22·25·28일 | 22~28일 모두 |
| [오늘 시간별 토큰과 비용](ui/today.png) | 두 막대 모두 x=930~937.5, 하단 y=311·423 | 두 막대 모두 x=914.5~931, 하단 y=368·507 |
| [30일, 두 건](ui/two-analytics.png) | 2.1K, 미캐시·캐시·출력 57.1%·28.6%·14.3% | 같은 합계와 비율, 각 항목의 수치와 입력 내 캐시율 33.3%도 노출 |

- **[기본 7일](ui/usage.png)** · 미캐시 600, 캐시 400, 출력 200이다. 양쪽 범례 비율은 50.0%, 33.3%, 16.7%로 일치한다. Rust는 캐시가 전체 입력 1,000에서 차지하는 40.0%를 별도로 붙이고, 이전 같은 시각 대비와 기록 불완전 경고를 표시한다. 오늘 한 건뿐인 표본에서 `+1,200 · incomplete history`가 함께 보인다. 이전 기간이 불완전할 때 증감을 잠정치로 낮춰 표시하면 증가와 수집 시작을 구별하기 쉽다.
- **[날짜 선택](ui/bucket.png)** · Swift는 선택 날짜·해제·해당일 모델을 막대 아래에 표시한다. Rust는 해당 구간의 세로선과 배경, 날짜·토큰 수·해제를 명시한다. 범위가 분명한 강조는 유지한다. 이 그림은 마지막 구간을 선택한 결과다. 포인터 드래그의 연속 반응은 미확인이다.
- **[모델별](ui/model.png)과 [전체 기간](ui/analyticsall.png)** · gpt-5.5 100%와 12월 합계가 같다. 한 달만 있을 때 Swift는 그래프 너비의 큰 부분을 막대로 쓰고 Rust는 가운데 폭을 제한한다. Rust에는 월·년 구간 선택도 있다. 장기간·다중 모델·무가격 모델의 모든 조합은 이 표본으로 검증할 수 없다.
- **[세션과 프로젝트](ui/sessions.png)** · Swift에는 세션 검색과 열 제목이 있다. Rust는 비교 비율 막대·토큰·점유율과 날짜를 행에 넣고 펼치기를 제공한다. 두 세션 이상은 동률, 긴 이름, 같은 날짜와 페이지 경계까지 확인할 필요가 있다. [Swift 표](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsAnalytics.swift#L220) · [Rust 표와 펼치기](../../../rust/apps/desktop/src/engine/view/dashboard/tables.rs#L403)
- **[도구](ui/tools.png)·[스킬과 메시지](ui/messages.png)·[모델 활동](ui/activity.png)** · 합성 도구 `exec_command`, 스킬 `local-example`, 사용자 메시지가 각각 1회다. 도구·스킬·메시지에서 Swift는 0인 날짜까지 선으로 잇고 Rust는 해당일 막대를 그린다. 모델 활동은 둘 다 선이며 Rust의 모델 행은 비용과 변화를 추가한다. 기간당 횟수는 막대를 유지해도 좋다. ‘호출 수’·‘메시지 수’·‘토큰 수’를 축과 접근성 설명에 붙여 지표가 바뀌는 지점을 명확히 한다.

그래프 구현은 [Swift 분석](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsAnalytics.swift#L145), [시간별 상세](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/AnalyticsViews.swift#L225), [Rust 그래프 높이와 눈금](../../../rust/platform/macos/src/native/settings/usage/dashboard/plots.rs#L37), [구간 렌더링](../../../rust/platform/macos/src/native/chart.rs#L108)에서 확인했다. Rust의 기본 분석 카드는 x=24, 너비 716pt, 안쪽 여백 18pt, 다음 카드까지 28pt다. 토큰 그래프는 문서 x=114, y=239, 608×182pt다. 두 그래프를 짝지을 때는 각 높이가 84pt다.

### 한도와 빈 상태

| 상태 | 실측 결과 | 개선 기준 |
|---|---|---|
| [Codex 정상](ui/limits.png) | 5시간 60% 사용, 40% 남음. 양쪽 막대는 잔량 40%다. Swift는 상대 리셋 시간, Rust는 요일·시각과 사용·잔여를 함께 표시한다. | 남은 비율을 바의 기준으로 명시하고 절대·상대 리셋을 함께 읽을 수 있게 한다. |
| [Claude 정상](ui/claude-limits.png) | 35% 사용, 65% 남음. [Claude 분석](ui/claude-usage.png)은 200토큰, 구성 70%·20%·10%로 같다. | 플랜과 선택 계정의 관계를 헤더에도 남긴다. |
| [이전 값이 남은 실패](ui/stale.png) | 둘 다 마지막 잔량 40%를 유지한다. Swift는 오프라인·마지막 값과 경과 시간, Rust는 `Stale`·시각과 연결 확인을 표시한다. | 마지막 성공 시각을 오래된 값 옆에 유지하고 다시 시도할 동작을 경고 바로 옆에 둔다. |
| [이전 값 없는 실패](ui/failed.png) | 두 앱 모두 한도 수치를 비우고 다른 계정 조회를 남긴다. Swift는 사용 불가가 두 곳에 보이고, Rust는 원인 안내와 설정을 남긴다. | 0%로 읽히지 않게 상태와 다음 행동을 한 번씩 표시한다. |
| [세션 파일 0개](ui/empty-overview.png) | 추가한 두 제공업체의 한도는 정상이다. Swift는 `Codex sessions not found`를 밝히고 이력에 흐린 0을, Rust는 `No local usage yet`와 대시를 쓴다. | 대시로 미측정과 실제 0을 구분하고, 세션을 시작한 다음 수동 새로고침하도록 안내한다. |
| [기록 없는 Codex 분석](ui/empty-codex.png)과 [Claude 분석](ui/empty-claude.png) | Swift는 `Usage unavailable`과 `Analytics updated`를 한 카드에 함께 넣는다. Rust는 합계·유형·세션·프로젝트의 빈 카드를 첫 화면에 반복한다. 문서 높이는 Swift 401pt, Rust 1,279pt다. | 기록이 없을 때는 상단에 이유와 다음 동작 한 번만 안내한다. 첫 세션이 들어오면 분석 카드를 표시한다. |
| [미추가](ui/nothing.png)·[검색 불일치](ui/none.png) | 제공업체 미추가는 추가 버튼, 검색 불일치는 빈 결과 문구로 구분된다. Rust 빈 사용량에는 [제공업체 연결](ui/onboarding.png)이 있다. | 검색어 지우기, 연결하기, 기간 늘리기를 서로 다른 동작으로 제공한다. |

## 6. 한국어·확대·키보드와 접근성

[![한국어를 요청한 840×560pt 라이트 화면에서 Swift의 영문 항목과 현지화된 날짜, Rust의 한국어 항목을 비교한다](ui/ko-usage.png)](ui/ko-usage.png)

**실측** · [일반](ui/ko-general.png)·[제공업체](ui/ko-providers.png)·[분석 라이트](ui/ko-usage.png)·[분석 다크](ui/ko-dark.png)를 확인했다. Swift는 `ko_KR`에서 월·일과 오후 표현이 바뀌고 메뉴 제목·행·범례는 영어로 남는다. Rust는 앱의 한국어 설정으로 제목, 검색, 탭, 범례와 조작 문구를 번역한다. Rust의 측정 시각은 `2026-12-28 19:48` 형식이고 Swift에는 `12월 28일 오후 7:49`가 보인다. 시계가 고정되지 않아 1분 차이를 계산 오차로 분류하지 않았다.

[![Rust의 464×380pt 한국어 화면에서 글꼴 100%와 150%를 비교한다](ui/compact-usage.png)](ui/compact-usage.png)

**실측** · [작은 일반](ui/compact-general.png)·[두 줄 제공업체](ui/compact-providers.png)·[분석](ui/compact-usage.png)의 150%에서 아이콘 막대는 유지되고 조작은 재배치된다. 분석에서는 기본 계정명이 빠지고 기간 선택이 팝업으로 바뀐다. 한국어 분석 문서가 3,106pt에서 3,966pt로 늘어난다. 같은 제목과 동일한 계정인지 확인할 방법을 전환 버튼의 도움말이나 접근성 값에도 남기는 것이 좋다.

[텍스트 높이 검사](ui/text-fit.tsv)에서 Rust 147개 화면의 직접 하위 텍스트 필드 8,138건을 읽었다. 할당한 폭에서 필요한 높이가 실제 높이를 1pt 넘게 초과한 건은 0개다. 같은 문구를 여러 크기에서 반복 측정한 수다. 가로 생략, 버튼 내부 글자, 자식 뷰, 스크롤 경계와 높은 대비에서의 가독성은 이 검사로 보장되지 않는다.

| 조작 | 코드에서 확인한 경로 | 실제 입력으로 확인할 통과 조건 |
|---|---|---|
| 탭과 제공업체 | [Swift 탭](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L225)과 [Rust 이동 메뉴](../../../rust/platform/macos/src/native/menu.rs#L24)에서 ⌘1·2·3은 개요·분석·한도, `⌘[`는 복귀다. ⌘⇧1·2는 Codex·Claude 선택이다. | 해당 대상이 없으면 비활성화되고, 전환 후 선택된 탭·제공업체를 VoiceOver가 한 번 읽는다. |
| 찾기·갱신 | Swift 사용량 헤더와 Rust 메뉴 모두 ⌘R을 둔다. [Rust ⌘F](../../../rust/platform/macos/src/native/menu.rs#L230)는 검색할 수 있는 화면에서만 추가된다. [편집 중 검색어 유지](../../../rust/platform/macos/src/native/settings.rs#L1028)는 조합 중인 한글을 보호한다. | ‘클로드’를 입력하는 도중 수치 갱신·크기 변경이 발생해도 조합이 끊기지 않는다. Escape로 지울 때 필터 범위와 원위치가 복구된다. |
| 그래프 | [Swift 차트](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsAnalytics.swift#L145)는 날짜·시리즈·값을 제공한다. Rust는 [좌우 화살표](../../../rust/platform/macos/src/native/chart.rs#L245), [구간별 설명과 선택 상태](../../../rust/platform/macos/src/native/chart.rs#L328), [고대비 분기](../../../rust/platform/macos/src/native/chart.rs#L117)를 둔다. | 좌우 이동과 포인터 선택이 같은 구간을 강조하고, 합계와 비용 양쪽이 같은 시간대를 가리킨다. 시스템 고대비와 색상 없이 구분 설정도 검사한다. |
| 정렬과 포커스 | [Swift 행](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProvidersSettingsView.swift#L384)의 음소거·제거 명칭과 [Rust 이동 버튼](../../../rust/platform/macos/src/native/settings/providers.rs#L274)이 있다. [Rust Space 처리](../../../rust/platform/macos/src/native/button.rs#L68)는 이동을 한 번만 보낸다. [사이드바](../../../rust/platform/macos/src/native/settings/sidebar.rs#L218)·[탭](../../../rust/platform/macos/src/native/settings/usage/dashboard.rs#L106)은 선택 상태를 전달한다. | 키를 길게 눌러도 한 칸씩만 이동하고, 이동한 행에 포커스가 남는다. 숨김·아이콘 상태에서도 여섯 섹션과 선택을 읽을 수 있다. |
| 상세 복귀 | [Rust 사용량 이력](../../../rust/apps/desktop/src/engine/usage.rs#L122)은 최대 64단계, [스크롤·포커스 기록](../../../rust/platform/macos/src/native/settings/navigation.rs#L37)은 최대 32곳이다. 검색·공유·섹션 전환 때 위치 이력을 비우며 [제공업체 복귀](../../../rust/platform/macos/src/native/settings/navigation.rs#L129)는 원래 행을 찾는다. | 깊이 1·32·33에서 복귀를 비교하고, 제공업체 검색 후 상세 진입·창 크기 변경·복귀에서 선택, 검색어, 스크롤이 의도대로 유지되는지 확인한다. |

위 표의 키 이벤트와 VoiceOver 읽기는 코드 검토에 그쳤다. 시스템 접근성 설정을 바꾸거나 실제 사용자 창에 키 입력과 드래그를 보내지 않았다.

## 7. 재현 방법과 근거

### 비교 대상

- Swift는 `6ae4bb7132a7d5af9088530f8f62c4edcefa0f2b`의 [Sources/CodeRim](../../../Sources/CodeRim/)과 [릴리스 설정](../../../Config/Release.env)이다. 두 경로의 작업 트리 차이가 없음을 확인했다. 현행 소스의 뷰와 로컬 테스트용 Swift 모듈을 사용했다.
- Rust는 `rust-rewrite`의 미커밋 작업 트리와 `.build/rust-rewrite/mac-preview-xvhtddje/CodeRim Preview.app`이다. 해당 `macos-build.json`의 입력 252개를 현 작업 트리에서 SHA-256으로 대조해 불일치 0개를 확인했다. Preview 2.1.41-rust.1, 빌드 20141.1, arm64·x86_64, `sparkleFeedConfigured=false`다. [입력 다이제스트와 실행 파일 해시](ui/provenance.json)
- 현재 macOS 27.3.1(26C91), Xcode 27.3(27C47), rustc 1.100.1, UTC, 2배 원본이다. Rust 비교용 렌더러를 복사한 디렉터리에서 별도 빌드했다. 기본 설정 그대로의 예비 캡처에서 `General-980-en-dark.png`·`Providers-980-en-dark.png`·`Notch-980-en-dark.png` 세 파일은 해당 패키지 `appkit/`의 PNG와 바이트 단위로 일치했다. 그 뒤 본 비교에서는 한도 알림을 양쪽 모두 켰다. 서비스 연결 전의 시작 화면은 초기 설정을 그대로 썼다.

### 입력과 절차

| 자료 | 합성 데이터와 재현 방식 |
|---|---|
| A | [Codex Orion](ui/fixtures/A/codex/sessions/live.jsonl)은 gpt-5.5, 입력 1,000 중 캐시 400, 출력 200이다. [Claude Lyra](ui/fixtures/A/claude/projects/Example/claude-sample.jsonl)는 입력 130, 캐시 생성 10·읽기 40, 출력 20이다. 5시간 한도 사용률 60%·35%, 갱신 시각에서 약 3시간 후 리셋으로 주입했다. |
| B | [오늘 Orion](ui/fixtures/B/codex/sessions/live.jsonl), [10일 전 Pegasus](ui/fixtures/B/codex/sessions/old.jsonl), [Claude](ui/fixtures/B/claude/projects/Example/claude-sample.jsonl)를 넣었다. Pegasus는 입력 800 중 캐시 200, 출력 100의 제목 없는 세션이다. 두 시점은 같은 달에 있고, 이전 기록은 7일 밖이며 30일 안이다. |
| C | 저장 항목 표시를 `Sample user`, 워크스페이스 `1`~`12`로 맞췄다. Swift는 로그인 데이터가 빈 메모리 모형을 사용했다. Rust는 같은 번호의 계정 패널을 만든 패키지의 기존 캡처다. |
| D | A의 두 제공업체와 합성 한도를 유지하면서 `codex/sessions`와 `claude/projects/Example`를 빈 디렉터리로 만들었다. 추가 전, 검색 불일치, 조회 실패와 구별해 확인했다. |

1. 별도 임시 폴더에 현재 Swift 비교 도구와 Rust 소스의 복사본을 두고 `HOME`, `CFFIXED_USER_HOME`, `TMPDIR`, `CODEX_HOME`, `CLAUDE_CONFIG_DIR`를 각각 격리했다. 실행 환경은 통신과 원래 사용자 홈의 앱 데이터·도구 데이터·키체인 파일에 대한 접근을 차단했다. 저장소는 임시 SQLite와 가상 계정·한도 응답만 썼다. 일반 앱은 실행하지 않았다.
2. [Rust 합성 입력 생성기](../../../rust/apps/desktop/src/engine/flow.rs#L21)의 빈 저장소와 고정 응답, [화면 전환 경로](../../../rust/apps/desktop/src/engine/flow/matrix.rs)를 임시 복사본에서 확장했다. 메뉴 막대나 일반 셸을 만들지 않고 `DeferredSettings`·계정 창·추가 시트의 비표시 뷰를 직접 렌더링했다. [캡처 함수](../../../rust/platform/macos/src/native/smoke.rs#L38)로 저장하기 전에 보이지 않는 창인지 확인했다.
3. Swift는 `.build/mac-restoration-oWeUgU/ref-ui`의 복사본을 현행 [설정 창 생성 경로](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsWindowController.swift#L71)와 연결했다. 위치 저장, 로그인 시작 상태, 업데이트, 모바일, 제공업체 검색 및 계정 공급원은 테스트 값으로 두었다. 사용량은 [실제 내장 뷰](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsView.swift#L17)에 같은 JSONL을 읽은 저장소와 목적지 상태를 주입했다. JSONL은 Swift와 Rust 복사본 사이의 바이트 일치를 확인했다.
4. 콘텐츠 980×680과 840×560, 외곽을 맞춘 추가 크기, Rust 464×380을 적용했다. 기본 측정은 오버레이 스크롤바, 464pt는 항상 보이는 스크롤바다. 영어·다크 기준에 한국어 요청과 라이트를 더했다. Swift는 `AppleLanguages`·`AppleLocale`, Rust는 앱 내 `ko` 플래그를 변경했다. 수동 새로고침·월요일 시작·숫자 축약·캐시·분석과 한도 표시를 기준으로 했다.
5. 동일한 자료를 재검증하려면 기준일을 **2026-12-28 UTC**로 고정하거나 두 파일의 시각을 같은 차이만큼 옮긴다. B는 오늘이 월초라면 이번 달 합계가 달라질 수 있다. 프로젝트·세션 비교는 각 초기 상태 → 같은 기간 → 맨 아래 순이다. 날짜 선택은 마지막 날짜 한 구간, 도구·메시지 비교는 최초 위치에서 각각 1,090·1,660pt를 내린 뒤 캡처했다.

### 그림과 표 읽는 법

- A·B·D의 원본 PNG 441장과 C의 새 Swift PNG 2장에서 대표 장면을 골랐다. [67개 비교판 명세](ui/captures.tsv)에 양쪽 원본 파일명·크기·SHA-256, 잘라낸 범위, 출력 배율과 해시를 남겼다. `swift02`·`rust02`는 A, `swift03`·`rust03`는 B, `swift04`는 C, `swift05`·`rust05`는 D다. `appkit/` 세 장은 같은 빌드의 정보 아이콘 1장과 워크스페이스 12개 계정 2장이다. 원본명은 임시 실행의 식별자다. 저장소에는 비교판·합성 입력과 선별한 측정 자료를 포함했다.
- 사이드바가 별도 레이어인 Swift의 비표시 뷰에서는 제목·시스템 배경 합성이 완전하지 않다. 기본 양쪽 그림에서 왼쪽 216pt를 제외했다. 외곽 비교는 Swift의 위쪽 제목 영역 52pt도 제외했고 Rust는 제목을 뺀 콘텐츠 뷰를 그대로 썼다. 기본 그림의 Swift 상단 빈 부분은 제목 예약 영역이다. 빠진 요소를 다시 그리지 않았다. `crop_pt`는 왼쪽 위 기준 x,y 또는 x,y,폭,높이다. 비교 설명 44pt와 가운데 여백 10pt만 덧붙이고 1배 또는 2배로 저장했다.
- [창 치수](ui/measurements.tsv)의 `max_scroll`은 `max(0, document_h + top_inset − scroll_h)`다. `layout_h`는 툴바 아래 높이다. [Rust 컨트롤](ui/controls.tsv)의 좌표는 스크롤 문서 왼쪽 위 기준으로 본문 안의 직접 하위 뷰만 담았다. 임시 경로는 가렸다. [시트 자료](ui/sheets.tsv)의 Swift 목록은 직접 측정했고 Rust 선택 목록은 패널 높이에서 [상하 100pt](../../../rust/platform/macos/src/native/settings/providers.rs#L436)를 뺀 값이다. 빈칸은 측정하지 않은 값이다.
- [검산 스크립트](ui/verify.py)는 Python 3 표준 라이브러리로 보고서·갤러리의 링크, PNG 해시와 크기, 합성 입력 합계, 창·행 측정값을 확인한다. 이 저장소에서 `python3 Documentation/RustRewrite/macOS-recheck/ui/verify.py`로 실행할 수 있다.

### 앞선 기록과 대조한 결론

먼저 현행 소스와 새 캡처를 대조한 뒤 [이전 화면 자료](../macOS-restoration/reference/README.md)와 [복원 목표](../macOS-restoration/interface.md)를 확인했다. 기본 콘텐츠에서 7일 막대 하단의 정렬, 오늘의 두 시간축, 제공업체 순서와 사용률은 다시 확인했다. 여기에 외곽을 맞춘 840pt 창과 10일 전 기록을 더하면 첫 화면의 비용·탐색 버튼과 기간 차이가 드러난다. 142pt 전환기와 한 시트에서 연속 추가는 복원 목표에 남아 있으며 이번 Rust 실측·소스에서는 각각 158.5pt와 상세 진입이었다.

**검증 한계** · 일반 앱 창, 메뉴 막대, 실제 툴바 합성, 키 이벤트나 운영체제 수준의 보조 기술을 조작하지 않았다. 숨은 뷰를 렌더링했으므로 활성 강조색, 포커스 링, 드래그, 외부 모니터, 실제 로그인 승인·알림·모바일 페어링·업데이트를 판정할 수 없다. 시각과 모바일 이름 등 일부 공급원은 테스트 값이다. Swift의 `Test Mac`과 Rust의 `Mac`은 모형을 초기화한 시점이 달라 발생한 차이여서 제품 결함으로 분류하지 않았다. 스크롤 뒤의 가시성, 기간과 표시 문구는 실측과 코드가 일치하는 범위에서 판단했다.
