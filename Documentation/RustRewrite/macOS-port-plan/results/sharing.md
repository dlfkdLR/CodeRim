# R7 위젯과 휴대폰 공유

[전체 검증](README.md) · [동작 005와 107–113](workflows.md) · [시험 이름](tests.tsv) · [빌드 식별값](builds.json)

## 위젯에서 앱 열기

[공통 URL 규칙](../../../../rust/crates/presentation/src/widget.rs), [위젯 표시 모델](../../../../rust/platform/apple-bridge/src/widget.rs), [SwiftUI 위젯](../../../../rust/apple/Widgets/WidgetExtension.swift), [AppKit 수신](../../../../rust/platform/macos/src/native/mod.rs)이 같은 형식을 사용한다. 기존 `coderim-preview://usage`는 사용량 창을 열고, 새 링크는 그 뒤에 화면과 카탈로그 ID를 붙인다.

| 입력 | 확인한 동작 |
|---|---|
| `/limits/claude`, `/today/codex`, `/history/codex` | 등록한 서비스의 한도·오늘·30일 분석으로 이동한다. |
| `/limits/gemini-cli`와 `/history/gemini-cli` | 등록된 서비스의 한도는 해당 상세로 간다. 로컬 분석이 없는 서비스의 이력은 일반 사용량으로 간다. |
| 등록 해제, 화면 공유 보호, 감시 범위 밖 | 일반 사용량으로 돌아간다. 등록, 저장 설정, 기본 로그인, 계정 전환과 새 동의 요청이 발생하지 않는다. |
| 잘못된 형식 | 쿼리·조각·인코딩 우회·추가 경로·명령·미등록 ID를 거절한다. 계정·세션 식별자와 검색어를 URL에 넣지 않는다. |

[엔진 검사](../../../../rust/apps/desktop/src/engine/tests/widget.rs)에서 70개 ID를 모두 왕복하고, 해제 후 같은 링크를 재생했다. [패키지 시험](../../../../rust/apple/Tests/WidgetSmoke.swift)에서는 4종의 지원 크기 9개를 밝음·어두움으로 그렸다. 한국어 단일 지표 5개와 접근 거절·데이터 없음까지 합쳐 PNG 25개다. 대표 화면은 [30일 이력](sharing/CodexMeterHistoryWidget-medium-dark.png), [큰 한도](sharing/CodexMeterLimitsWidget-large-light.png), [오늘 토큰](sharing/metric-todayTokens-ko.png)이다. 값이 없거나 기한이 지난 경우와 실제 0을 구별한다. 설치된 WidgetKit의 갱신·클릭과 종료된 앱을 깨우는 과정은 별도 실기 항목이다.

## 전송 전에 확인하는 내용

[데스크톱 공유](../../../../rust/apps/desktop/src/engine/mobile.rs)와 [휴대폰 모델](../../../../rust/crates/mobile/src/)에서 같은 데이터로 공개 범위를 계산한다. 연결 전 컴퓨터 이름과 중계 주소, 오늘 수량, 대표 한도, 작업 수, 제목 공개 여부를 먼저 보여 준다. 기본값은 제목 제외다. 제공자 표제와 한도 이름에 계정명이나 조직 표시명이 섞이면 카탈로그 이름과 시간 구간을 사용한다. 화면 공유 중에도 숫자가 전송될 수 있어 공유 중지 동작을 노출한다.

- [합성 수신기 대조](../../../../rust/apps/desktop/src/engine/tests/phone_preview.rs)에서 미리보기만 열었을 때 전송은 0회였다. 승인 후 첫 수신 자료가 미리보기와 일치했다. 오늘 1,200토큰, 한도 두 창과 최대 64개 작업을 확인했고 제목과 비공개 원문은 빠졌다.
- 공개 범위가 변경되면 이전 동의와 대기 중인 전송을 취소한다. 승인 응답이 뒤늦게 와도 새 연결이 되지 않는다. QR 만료·취소·닫기 후 초점 복귀와 오래된 응답 폐기는 Rust와 비가시 AppKit에서 검사했다.
- [iPhone UI 시험](../../../../rust/apple/Tests/PhoneUITests.swift)에서 컴퓨터 2대 중 하나를 해제하고 [남은 기기 메뉴](sharing/RemainingDeviceMenu.png)를 다시 열어 선택했다. 해제한 항목은 사라졌고 남은 기기의 설정을 다시 열 수 있었다. [기기 제거](sharing/DeviceRemoved.png) · [서버 제거 실패 후 재시도](sharing/RetryRemoval.png) · [한국어 대시보드](sharing/DashboardKO.png)

iPhone 17 Pro 시뮬레이터의 iOS 27.3에서 단위 13건과 UI 7건이 두 차례 통과했다. 최종 회차의 20건만 판정에 썼다. iOS 기기 대상 Release와 시뮬레이터 대상 Debug, Live Activity 확장도 빌드했다. 실제 카메라, 푸시, 백그라운드 동작과 외부 중계 서버는 합성 시험에서 제외했다.
