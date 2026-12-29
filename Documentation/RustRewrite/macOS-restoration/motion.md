# 노치와 설정의 애니메이션·입력 사양

[복원 계획](README.md) · [화면별 사양](interface.md) · [검증](verification.md)

움직임은 각 화면의 기능에 포함한다. 정지 화면이 비슷해도 접힘 도중 글자가 밖으로 나오거나, 카드로 마우스를 옮길 때 닫히거나, 갱신 중 클릭 대상이 바뀌면 해당 화면은 미완료다.

## 원본 해석과 구현 위치

- Swift [NotchMotion](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchMotion.swift)은 스프링을 `response`(초)와 `dampingFraction`(감쇠 비율)으로 정의한다. 아래의 **0.42 / 0.78**은 이 두 값이다. 420ms에 강제로 멈추는 고정 길이로 해석하지 않는다. 시간 곡선은 아래에 ms로 구분했다.
- [원본 크기 단위](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchDesign.swift#L15) `px(n) = n × 44 / 117 pt`다. 여기에 [크기 배율](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchSize.swift) 0.8·1·1.25를 원본과 같은 요소에 한 번만 적용한다. `px(24)`를 24pt로 옮기지 않는다.
- 복원 전 Rust는 위치를 즉시 반영했고 반복 효과를 50ms 단위로 갱신했다. [활동 원호](../../../rust/crates/presentation/src/activity.rs)의 상태 계산에 [스프링](../../../rust/crates/presentation/src/notch/motion.rs)과 [장면 배치](../../../rust/platform/macos/src/native/notch/scene.rs)를 연결했다. [Swift와 전환 및 곡선 대조](reference/README.md)에서 실측값을 확인할 수 있다.
- 공통 계산은 `presentation`의 시간 입력을 받는 순수 함수로 둔다. macOS의 그리기·레이어 수명은 `platform/macos/src/native`가 맡는다. AppKit의 네이티브 버튼·시트·메뉴에는 시스템 동작을 유지한다. 앱이 그리는 노치와 차트만 별도 보간한다.

## 노치 원본에서 옮길 움직임

| 대상·계기 | 원본 값과 표현 | 검사할 장면 |
|---|---|---|
| [손잡이 펼치기·접기](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L162) | 0.42 / 0.78. 화면 가장자리 접점을 고정하고 곡선 외곽과 마스크를 함께 바꾼다. | 네 변 모두 중심이 흘러가지 않고 링과 숫자가 검은 외곽 밖으로 새지 않는다. |
| [셀 순차 등장](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L198) | 0.36 / 0.82. 첫 셀부터 `min(순번 × 45, 180)ms` 지연, 투명도와 가장자리 방향 `px(28)` 이동. | 순번 0·1·2·3·4·9의 지연은 0·45·90·135·180·180ms. 텍스트가 따로 확대되지 않는다. |
| [설정 원호](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L156) | 열 때 마지막 셀 뒤 순서, 접을 때 지연 없이 200ms ease-in으로 실루엣 안에 합쳐진다. | 접히는 모서리에 원호가 뒤늦게 남지 않는다. |
| [설정 아이콘 호버](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/SettingsOrb.swift#L82) | 0.36 / 0.70. 기어가 −60°에서 0°로, 크기 0.5 → 1, 기존 원호는 흐려진다. | 원호의 바깥 부분과 실제 클릭 범위가 일치한다. |
| [계정 버튼과 연결부](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L92) | 버튼 0.30 / 0.82, 들어올 때 80ms 뒤 0.65 → 1과 `px(24)` 이동. 나갈 때 지연 없음. 연결부 0.32 / 0.86. | 두 버튼 사이, 팝오버가 열린 동안 유지한다. 숨긴 버튼은 클릭·키 순서에서 제외한다. |
| 조작부 위·아래 이동 | [양 끝의 교차 전환](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L125) 240ms ease-in-out. 새 끝 `px(24)`, 이전 끝 `px(16)` 오프셋. | 링을 가로질러 버튼이 지나가지 않는다. 이전 버튼이 계속 눌리지 않는다. |
| [카드 표시와 이동](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L30) | 카드 등장에 투명도와 `px(24)` 이동. 다른 링으로는 0.50 / 0.86, 같은 카드 안의 내용은 160ms ease-in-out으로 바뀐다. | 1 → 3 → 2번을 빠르게 훑어도 카드 하나만 남고 꼬리와 대상이 일치한다. |
| [포인터 선택·해제](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L453) | 선택 변경 요청 0.18 / 0.85, 해제 180ms ease-out. 카드 이탈 유예 250ms, 패널 접기 유예 450ms. | 선택과 위치 애니메이션을 직렬로 더하지 않는다. 원본의 실제 위치 궤적을 기준으로 맞춘다. |
| [카드 높이·행 전환](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/TooltipCard.swift#L69) | 내용은 최종 자연 높이에 배치하고 마스크와 외곽을 바꾼다. 상태·세션 내용은 160ms 교차 전환한다. | 한도 1개 ↔ 여러 그룹, 세션 접기·펼치기에서 줄바꿈과 꼬리 위치가 중간에 튀지 않는다. |
| [한도 수치와 초기화](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L50) | 사용 원호와 색, 숫자 변화는 0.90 / 0.90. 원호 목표가 0이면 850ms ease-in-out으로 12시까지 회수한다. | 70 → 90 → 0, 잔여 표시 반전, 무측정. 끝점은 범위 안에 있고 0에서 점이 남지 않는다. |
| [개별 새로고침](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L79) | 누르는 동안 0.93배, 0.30 / 0.62. 시작에 950ms 곡선 `(0.32, 0, 0.14, 1)`으로 원호만 360° 한 번 회전한다. | 응답이 즉시 와도 무한 회전하지 않는다. 연속 클릭 시 이미 진행 중인 요청과 회전을 중복 시작하지 않는다. |
| [작업 중·입력 대기](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L173) | 안쪽 ¼원은 1.1초마다 선형 1회전. 대기는 한 바퀴의 불투명도 1 ↔ 0.3, 편도 900ms. 투명도 줄이기에서 최저 0.65. | 한도 수치가 오래돼도 실제 작업 신호는 별도다. 상태가 바뀌면 이전 반복 효과는 끝난다. |
| [세션별 상태](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/TooltipCard.swift#L204) | 작업 ¾원은 1.4초마다 1회전. 대기 ½원, 유휴 온전한 원, 정보 없음은 빈 상태다. | 동작을 줄여도 호의 길이와 텍스트로 구별한다. |
| [그라데이션](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRingStyle.swift#L56) | 고정된 호 뒤에서 색상 전체가 3초 주기로 돈다. [원본의 색 갱신](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L136)은 초당 최대 30회다. | 각도 경계에서 이음새가 없고 팔레트끼리 위상이 맞는다. 옵션 꺼짐·0·접힘·숨김에서 중단한다. |
| [다른 화면 변으로 이동](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L602) | 160ms 동안 사라지고 새 변에 접힌 상태로 배치한다. 다시 열 조건일 때만 50ms 뒤 펼친다. 원본은 320ms에 완료 누락도 처리한다. | 연속 변 변경, 중간 숨김, 디스플레이 제거, 시스템이 완료 콜백을 주지 않는 경우에도 최종 위치를 한 번만 확정한다. |

## 클릭과 상태 우선순위

1. 숨김·창 제거·공유 보호·계정 변경은 진행 중인 효과보다 우선한다. 이전 계정명·세션 제목이 한 프레임이라도 비치지 않게 이전 그림과 접근성 값을 즉시 폐기한다. 공유 모드에서 허용한 가려진 수치는 그대로 유지한다.
2. [손잡이·링 클릭](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L532)은 계정·설정 버튼, 유효한 완료 작업 복귀, 접힌 손잡이 열기, 펼친 링 개별 갱신 순으로 처리한다. 세션 행·카드 버튼은 자신이 가리키는 동작만 수행한다. ⌥ 드래그는 이동이 확정되면 클릭으로 다시 처리하지 않는다.
3. [완료 알림](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift#L525)을 켰으면 5초간 보여 주고 [2초의 클릭 유예](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L710)를 적용한다. 숨김이나 발표 중에는 자동으로 열지 않는다. 사용자가 붙잡고 있으면 닫지 않되 복귀 대상의 만료는 연장하지 않는다.
4. 포인터가 손잡이 → 링 → 여백 → 카드 → 계정 메뉴를 건널 때 예약한 닫기를 취소한다. `Keep open`은 이번 사용 동안만, ‘항상 열기’는 설정으로 유지한다. 빠르게 재진입하면 현재 위치와 속도에서 방향을 바꾼다.
5. [휠](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L799)은 패널 위에서 큰 축을 사용한다. 절댓값 0.1 이하를 무시하고 이동 간격은 200ms 이상이다. 카드 안에서는 긴 내용을 스크롤한다. 이전·다음으로 끝을 넘지 않고 현재 선택과 페이지를 함께 갱신한다.

## 설정·차트·시트

| 화면 | 원본에서 확인한 효과 | 계획 |
|---|---|---|
| 오늘·기간 합계 | [오늘](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsOverview.swift#L93)과 [기간 상세 합계](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/PeriodDetailView.swift#L26)는 숫자 전환 240ms ease-out, [세부 수치](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/PeriodDetailView.swift#L188)는 200ms다. | 고정 폭 숫자, 단위와 기준선은 고정한다. 계정·기간의 의미가 달라지면 이전 수치부터 세지 않는다. |
| 버튼·상태 | [메뉴 호버](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuInteractionStyle.swift#L35) 120ms, [설정 버튼](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsComponents.swift#L387) 140ms, [하단 상태 변경](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L636) 180ms ease-out이다. | 미세한 채움과 상태 변화만 적용한다. 키보드 포커스, 오류, 선택 표시는 즉시 보인다. |
| 탭·새로고침 | [실제 설정 탭](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L206)은 선택 밑줄과 본문 불투명도 전환을 정의한다. [180ms 탭 전환](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L465)과 [500ms 버튼 회전](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L647)은 구형 별도 메뉴 분기에 있다. | **개선안**으로 설정 탭 내용에 180ms ease-out 전환과 상단 갱신 버튼에 500ms 한 바퀴를 시험한다. Swift의 기존 설정에서 보장되던 시간으로 기록하지 않는다. |
| 제공업체 추가와 연결 | [연결 경고](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProviderPickerView.swift#L167)는 위에서 이동과 불투명도를 조합한다. | 시트 열고 닫기는 시스템 동작을 따른다. 경고는 160ms 교차 전환을 제안한다. 연속 재시도 때 선택 카드와 스크롤 위치를 지킨다. |
| iPhone 페어링 | [카드](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/MobileSettingsSection.swift#L12)는 0.50 / 0.86, 위쪽 기준 0.97배와 불투명도. 120ms 뒤 550ms ease-in-out으로 중앙에 둔다. | QR 자체는 정수 배율과 충분한 여백을 지킨다. 사용자 스크롤·취소·만료·화면 이탈 시 예약 이동을 취소한다. |
| 차트·세션 상세 | [분석 화면](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsAnalytics.swift)은 계열·날짜·펼침을 구분한다. 모든 그래프의 공통 전환 시간은 지정하지 않는다. | **개선안**으로 같은 단위의 계열만 180ms 이내에 전환한다. 다른 기간·단위는 짧은 교차 전환, 선택선·툴팁·키 이동은 즉시 반영한다. 숫자를 과장하는 반동이나 매번 0부터 그리기는 제외한다. |

## 구현·검증 기준

- 한 화면 내 같은 서비스·한도·세션에 안정적인 식별자를 쓰고, 새 상태와 직전 상태의 차이만 갱신한다. 렌더러는 표시 중간값·속도·목표·시작 시각·취소 세대를 보존한다. 작업이나 숫자에 변화가 없으면 재생하지 않는다.
- 표시 시계는 단조 증가 시간으로 계산하고 보이는 화면의 갱신에 맞춘다. 레이어로 처리할 수 있는 변환과 투명도는 Core Animation을 쓴다. 형태·마스크·포인터 영역은 같은 기하값을 공유한다. 매 프레임 전체 창이나 모든 접근성 요소를 다시 만들지 않는다.
- 전환 중에는 현재 보이는 컨트롤만 동작하게 한다. 움직이는 항목을 누른 뒤 데이터가 교체되면 누를 때의 ID를 검증하거나 취소한다. 늦게 도착한 종료 콜백은 새 선택·창·세대에 적용하지 않는다.
- **동작 줄이기**를 켜면 이동·확대·반동·반복 회전·맥동·숫자 굴림·순차 등장·자동 스크롤 애니메이션을 즉시 종료하고 최종 배치로 간다. 작업 상태는 호의 모양과 텍스트, 갱신은 정지 아이콘과 접근성 상태로 표현한다. 클릭 유예·사용자 알림 유지 시간은 보존한다.
- **투명도 줄이기·대비 증가**에서는 불투명 배경과 선명한 상태 기호를 쓴다. 접힘·숨김·잠금·화면 분리·창 닫기·앱 종료 때 반복 동작을 해제한다. 장면 복귀 시 이미 지난 애니메이션을 몰아서 재생하지 않는다.
- 정지·시작·중간·정착을 가상 시계로 재생한다. 60Hz와 120Hz에서 같은 실제 시각의 상태를 비교하고 스프링 응답값과 실제 정착 시간을 구분해 기록한다. [원본 노치 렌더링 시험](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/Notch/NotchRenderTests.swift)·[비율 초기화](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/Notch/ProviderRingResetTests.swift)·[접힘](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/Notch/NotchDismissalTests.swift)·[수명](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/Notch/NotchWindowLifecycleTests.swift)을 Rust의 시간·입력 시험과 대응시킨다.
