# 같은 기록으로 본 Swift와 Rust의 macOS 화면

[복원 기록](../README.md) · [검증 기준](../verification.md) · [변경 전 화면](../../macOS-comparison/screens.md)

**왼쪽은 Swift 2.1.41, 오른쪽은 Rust Preview 2.1.41-rust.1이다.** 두 앱에서 같은 1,200토큰과 추정 비용 0.0092달러를 확인했다. 오늘 상세에서는 시간별 토큰과 비용, 모델이 모두 첫 화면에 들어온다. 7일 분석의 막대 기준선을 맞췄다. 화면 상단의 작은 링과 큰 링은 카메라 높이를 고정한 결과 [비교 목표](../verification.md)보다 위치 차이가 크다.

## 7일 사용량 분석

[![같은 로그를 읽은 Swift와 Rust의 일주일 누적 막대와 범례](analytics.png)](analytics.png)

- 총 입력 1,000에는 캐시 400이 포함된다. [Swift의 계열 계산](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageAnalyticsPresentation.swift)과 [Rust의 막대 검사](../../../../rust/platform/macos/src/native/smoke/usage.rs)가 사용하는 순서는 미캐시 입력 600, 캐시 입력 400, 출력 200이다. 두 범례 모두 50.0%, 33.3%, 16.7%를 표시한다. Rust는 입력 중 캐시 비율 40.0%도 따로 보여 준다.
- 둘 다 216pt 사이드바 옆에서 24pt를 띄워 카드를 시작한다. Swift는 카드 위에 제목과 분류 선택기를 놓고 날짜 눈금을 세 개만 표시한다. Rust는 카드 안에 제목, 선택기, 직전 기간 대비 변화량을 담고 일곱 날짜를 표시한다.
- 창 상단부터 마지막 날 막대 위까지 Swift 335.5pt, Rust 334pt다. 첫 대조에서 8pt 차이가 났던 막대 아래쪽은 [차트 높이](../../../../rust/platform/macos/src/native/settings/usage/dashboard/plots.rs)를 190pt에서 182pt로 줄여 양쪽 모두 473pt가 됐다. 2배율 원본에서 색이 채워진 첫 행과 끝 행의 다음 경계를 쟀다. Swift의 다음 항목인 `Usage by type` 제목은 첫 화면에 보인다. Rust에서는 다음 카드의 윗부분까지만 보인다.

## 오늘의 시간별 사용량과 비용

[![Swift와 Rust의 오늘 토큰 1,200과 같은 시간대의 비용 및 모델](today.png)](today.png)

[Swift의 사용량 상세](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/AnalyticsViews.swift)에서 `Today`를 선택한 상태와 [Rust의 오늘 상세](../../../../rust/apps/desktop/src/engine/flow/matrix.rs)를 대조했다. 두 화면 모두 19시 구간의 토큰과 비용 막대가 가로로 정렬되고 아래에 `gpt-5.5`가 보인다. Swift는 비용을 합계 옆에, Rust는 비용 그래프의 제목 옆에 둔다. Rust의 [시간별 그래프 높이](../../../../rust/platform/macos/src/native/settings/usage/dashboard/plots.rs)는 기본 글자 크기에서 각각 84pt다. 기간 선택에는 이번 주와 이번 달도 있다.

## 개요와 계정 한도

[![두 앱의 개요와 기간별 1.2K 합계, 사용량과 프로젝트 및 세션 이동 버튼](overview.png)](overview.png)

오늘, 이번 주, 이번 달, 로컬 누적이 모두 1.2K다. 제공업체 옆의 계정 표시와 오른쪽 `Switch` 버튼, 하단의 사용량·프로젝트·세션 순서가 같다. Swift의 `Include ChatGPT history` 링크도 복원했다. Rust는 연결 전에는 Codex 설정으로 안내하고, 승인된 연결이 있으면 개요에서 바로 이력 조회를 켜거나 끈다. Rust는 조회 시각과 마지막 활동 시각을 나눠 보여 준다.

[![Codex의 5시간 한도 40% 잔여 막대와 다른 계정 한도 조회 버튼](limits.png)](limits.png)

5시간 한도의 60%를 사용했으므로 두 막대 모두 40%가 차 있다. Swift는 잔여율과 초기화까지 남은 시간을, Rust는 사용률·잔여율과 초기화 시각을 표시한다. 다른 계정의 한도만 보는 버튼은 Swift에서 막대 위, Rust에서 막대 아래에 있다. 계정 전환이나 원격 조회는 실행하지 않았다.

## 제공업체 목록과 Codex 상세

[![Codex 60%와 Claude Code 35%를 보여 주는 목록과 정렬 및 음소거 제어](providers.png)](providers.png)

[Swift 목록](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProvidersSettingsView.swift)과 Rust 모두 Codex와 Claude Code 순서로 5시간 사용률 60%, 35%를 표시한다. 각 행에 정렬 손잡이, 로고, 알림, 상세, 제거가 있고 두 행 아래에 추가 버튼이 있다. Rust에는 순서 이동 화살표와 기록 이전·복구 항목도 있다. Swift의 Claude 행에는 시험 계정과 플랜이 함께 보인다.

[![뒤로 가기와 Codex 상태 카드, 계정과 한도 및 분석 스위치 비교](codex.png)](codex.png)

[Swift 상세](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProviderSettingsView.swift)와 Rust 모두 목록으로 돌아가기, 서비스 카드와 새로고침, 계정, 한도, 분석 순서다. Rust는 계정 관리와 기기 사용량 수집을 계정 영역에, 알림 음소거를 한도 영역에 둔다. 같은 높이에서 Swift는 에이전트 세부 정보까지, Rust는 예상 비용까지 온전히 보인다.

## 노치와 카드

[![오른쪽 중간 크기 노치의 Codex 링과 5시간 및 주간 카드 비교](notch.png)](notch.png)

두 쪽 모두 [노치 시험값](../../../../rust/crates/presentation/src/lib.rs)을 사용했다. 오늘 1,200토큰, 5시간 60%, 주간 20%, 플랜은 `Test plan`이다. Swift는 사용률과 잔여율을 함께 표시하고, 이 Rust 시험값은 사용률만 담는다. Rust 카드에는 상세 이동과 전체 갱신도 보인다. 중간 크기에서 오른쪽 카드 높이는 Swift 188.5pt, Rust 198.5pt다. 회색은 투명 영역을 구분하는 배경이다.

[Swift 뷰](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift)와 [Rust AppKit 캡처](../../../../rust/platform/macos/src/native/smoke/notch/matrix.rs)의 링을 네 변과 세 크기에서 재었다. 아래 수치는 화면 가장자리에서 링 중심까지의 수직 거리다. 각 칸은 **Swift / Rust** 순서이며 단위는 pt다.

| 위치 | 작게 | 중간 | 크게 |
|---|---|---|---|
| 왼쪽 | 28 / 28 | 35 / 35 | 43.5 / 43.75 |
| 오른쪽 | 28.5 / 28 | 35.5 / 35 | 44 / 43.75 |
| 위쪽 | 58.5 / 66 | 73 / 73 | 91.5 / 81.75 |
| 아래쪽 | 49.75 / 49.5 | 62.5 / 62 | 77.5 / 77.5 |

회색 링 트랙의 바깥 경계로 중심을 구했다. 2배율이므로 픽셀 한 칸은 0.5pt이며 경계의 중점은 0.25pt 단위다. 중간 크기 지름은 네 변 모두 44pt다. 12개 조합 중 10개에서 위 표의 거리 차이가 0.5pt 이하다. 상단에서 작은 크기는 7.5pt, 큰 크기는 9.75pt 차이가 난다. [Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchViewModel.swift)는 카메라 높이 38pt까지 0.8배 또는 1.25배로 그린다. [Rust](../../../../rust/platform/macos/src/layout.rs)는 카메라 높이를 38pt로 고정한다. 실물 카메라에 가려지는 정도는 화면 밖 렌더링으로 판단할 수 없다.

## 펼치기와 수치 변경

[![오른쪽 노치의 접힘, 펼치는 도중, 가장 깊어진 시점과 안착 직후의 Swift 및 Rust 화면](motion.png)](motion.png)

위는 Swift, 아래는 Rust다. 오른쪽 중간 크기 노치에서 제공업체 한 개를 펼쳤다. Swift는 창을 화면에 띄우지 않고 `NSHostingView`를 그렸다. 표기한 시각은 펼치기 요청부터 비트맵 복사를 시작하기 직전까지다. Rust는 [AppKit 자체 시험](../../../../rust/platform/macos/src/native/smoke/notch/matrix.rs)에서 실제 그리기 함수에 경과 시간을 직접 지정했다.

| 측정 항목 | 접힘 | 펼치는 중 | 최대 깊이 부근 | 안착 |
|---|---|---|---|---|
| Swift 경과 시간 | 시작 전 | 87.5ms | 346.1ms | 701.5ms |
| Rust 경과 시간 | 시작 전 | 80ms | 336ms | 700ms |
| Swift / Rust 몸체 깊이 | 10 / 10pt | 35 / 32.5pt | 71 / 71pt | 70 / 70pt |
| Swift / Rust 링 세로 위치 | 보이지 않음 | 아래 23.25 / 25.75pt | 위 11 / 11pt | 위 10 / 10pt |

패널 중앙선을 따라 불투명도 50% 이상인 몸체 깊이를 재고 노란 호의 가장 오른쪽 세 픽셀 열에서 위아래 경계의 중점을 구했다. 링의 세로 위치는 패널 중앙 기준이다. 두 앱 모두 링이 아래에서 올라오고, 몸체는 최종 깊이보다 1pt 더 펼쳐졌다가 돌아온다. 두 번째 열에서는 Rust 로고가 더 많이 가려지고 설정 호가 옅게 보인다. Swift에서는 설정 호가 보이지 않는다. Swift를 세 번 실행했을 때 첫 중간 캡처는 87.5~90.0ms, 깊이는 35~36pt였다.

[Rust의 링 배치](../../../../rust/platform/macos/src/native/notch/scene.rs)는 움직이는 윤곽의 시작점에서 첫 셀까지의 여백을 유지한다. [마우스 위치 판정](../../../../rust/platform/macos/src/native/notch/input.rs)과 [접근성 버튼](../../../../rust/platform/macos/src/native/notch/targets.rs)도 이 배치를 따른다. 자체 시험은 애니메이션이 켜진 상태에서 125ms에 첫 버튼의 위치와 깊이, 클릭 결과를 확인하고, 윤곽 밖에 있는 마지막 버튼이 숨겨지는지 검사한다.

### 스프링 곡선

[Swift의 스프링 설정](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchMotion.swift)을 SwiftUI의 `Spring.value`에 넣고 [Rust의 Motion.value](../../../../rust/crates/presentation/src/notch/motion.rs)와 대조했다. 시작값 0, 목표값 1, 초기 속도 0으로 0~1,500ms를 1ms 간격으로 읽었다. 네 곡선에서 총 6,004쌍이다.

| 움직임 | 80ms 진행값 양쪽 | 최고값 양쪽 | 최고 시점 양쪽 | 최대 절대차 |
|---|---|---|---|---|
| 노치 열기 | 0.3783647 | 1.01992374 | 336ms | 0.00039697 |
| 셀 표시 | 0.4512840 | 1.01109948 | 314ms | 0.00013591 |
| 카드 이동 | 0.2845696 | 1.00501894 | 490ms | 0.00038159 |
| 사용률 변경 | 0.1118422 | 1.00152375 | 1,032ms | 0.00049743 |

오른쪽 중간 크기에서 [Swift의 접힘 깊이](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchLayout.swift) 9.78pt와 펼친 깊이 69.95pt 사이를 위 진행값으로 계산하면 80ms의 예상 깊이는 32.54pt다. Rust의 실제 80ms 캡처에서는 32.5pt였다. 두 앱의 캡처 시점이 달라 같은 시각의 픽셀 일치 여부는 판단할 수 없다. 화면 주사율에 따른 부드러움과 프레임 누락, 중간에 방향을 바꿀 때의 체감은 별도 확인이 필요하다.

macOS에서 Swift와 Rust 도구가 설치되어 있으면 저장소 루트에서 [곡선 비교](check_motion.py)를 다시 실행할 수 있다.

```sh
python3 Documentation/RustRewrite/macOS-restoration/reference/check_motion.py
```

## 캡처 조건

- Swift 기준 커밋은 `6ae4bb71`이다. Rust의 설정 여섯 장은 [검증한 최종 번들](../results.md)의 AppKit 검사에서, 노치와 전환은 같은 작업 중 노치 비교용으로 만든 빌드에서 가져왔다. macOS 27.3.1, Apple Silicon, 영어, 어두운 모드, 기본 글자 크기, 2배율, UTC로 확인했다.
- 설정 화면은 [Rust가 만든 두 테스트 로그](../../../../rust/apps/desktop/src/engine/flow.rs)를 Swift의 격리된 수집기에 그대로 복사하고 원본과 바이트 단위로 대조했다. 기록 시각은 2026년 12월 28일 19시 22분 12초 UTC다. 두 앱의 집계 시계를 독립적으로 실행해 화면에 표시되는 확인 시각은 다를 수 있다. 노치 시험은 위 로그와 별도다.
- Swift는 [설정 창](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsWindowController.swift)의 임시 사본에서 창 위치 저장을 끄고 테스트용 탐색 상태, 서비스 선택 목록, 계정과 한도, 로그 경로를 주입했다. 별도 홈과 SQLite를 사용하고 네트워크를 차단했다. Rust는 [실제 엔진의 설정 상태](../../../../rust/apps/desktop/src/engine/flow/matrix.rs)를 [AppKit에서 캡처](../../../../rust/platform/macos/src/native/smoke/matrix.rs)했다.
- 980×680pt 창에서 왼쪽 216pt와 위쪽 52pt를 제외한 같은 764×628pt를 나란히 놓았다. 창 장식과 사이드바는 비교 그림에서 제외했다. 노치는 오른쪽 변과 패널 세로 중심을 맞췄다. Swift는 `ImageRenderer`, Rust는 네이티브 패널의 비트맵을 사용했다.
