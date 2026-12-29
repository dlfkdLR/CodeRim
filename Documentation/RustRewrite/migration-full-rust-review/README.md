# migration/full-rust에서 가져올 구현

**먼저 Claude Code의 작업 상태 판정과 이전 대화 검색을 보강하고, UI 작업에는 노치 비교 도구를 붙이는 순서를 권한다.** 세 부분 모두 현재 앱에서 사용자에게 보이는 차이를 직접 확인했거나 재현에 필요한 기준을 확보했다. 대용량 파일 복제는 실제 수집 지연 빈도를 측정한 뒤 선택적으로 적용할 가치가 있다.

[원격 브랜치](https://github.com/dlfkdLR/CodeRim/tree/migration/full-rust) · [검토한 커밋](https://github.com/dlfkdLR/CodeRim/commit/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42) · [관찰값](observations.json) · [노치 1,470개 조합](notch.csv) · [현재 앱의 복원 기록](../macOS-restoration/results.md)

| 순서 | 가져올 내용 | 적용 후 확인할 기준 |
|---|---|---|
| 1 | Claude Code의 완료·중단 판정 규칙 | 새 완료 기록은 오래된 작업 표시를 지우고, 과거 완료 기록은 새 입력 대기를 유지한다. 중단 시 완료 알림이 뜨지 않는다. |
| 2 | 이전 대화의 지역화 검색 | 원격에서만 검색된 한글·악센트 3건을 찾아내고, 기존 일치·불일치 결과 4건은 유지한다. |
| UI 조정 전 | 노치 시점별 비교 도구와 입력 시나리오 | 전환 5종의 각 17개 시점에서 윤곽과 입력 영역을 비교한다. 카메라가 있는 화면은 작은 크기와 큰 크기 모두 실물로 확인한다. |
| 후속 | 대화 제목과 활성 하위 작업 | 이름 숨김이 적용되고, 부모가 종료된 뒤 자식 행이 남지 않는다. |
| 조건부 | 대용량 로그의 읽기 전용 복제 | 지속적으로 기록하는 파일에서 반영 지연이 줄고, 마지막 합계와 중복 방지가 유지될 때 적용한다. |

## 검토 범위

2026년 12월 28일 UTC에 원격 브랜치의 최신 커밋을 재확인해 `ef7b4adc`로 확인했다. 현재 `rust-rewrite` 작업본은 공통 기준 `6ae4bb71` 이후의 미커밋 구현을 포함한다. 직전 macOS 빌드 명세의 입력 252개가 모두 이 작업본과 일치했다. 두 버전의 소스를 별도로 복사해 Apple Silicon Mac에서 합성 자료로 대조했다. 사용 중인 앱이나 계정을 열거나 변경하지 않았다.

원격의 [아키텍처 문서](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Documentation/RustMigration/ARCHITECTURE.md)에서 macOS 설정과 노치의 화면 구성은 여전히 SwiftUI·AppKit이 맡는다. Rust가 노치 배치·상태 계산, 수집·집계, 일부 DB 처리와 플랫폼 연동을 맡는다. Windows도 WPF 호스트를 유지한다. 현재 Preview의 Rust 엔진과 네이티브 렌더러를 유지하고 필요한 계산과 검증 사례를 분리해 이식하는 편이 적합하다.

**통째로 병합하지 않는 이유**는 두 작업의 구조와 파일 배치가 겹치기 때문이다. 원격은 공통 기준보다 1,787개 커밋 앞서 있고 1,845개 파일이 달라졌다. 이 Mac에서 원격의 `Rust/`와 현재의 `rust/`는 같은 디렉터리로 해석된다. 별도 경로에 소스를 추출하고 기존 크레이트 단위로 옮겨야 로컬 미커밋 변경과 두 Cargo 작업 공간의 충돌을 피할 수 있다.

## 1. Claude Code 작업 상태와 표시 이름

**가져올 부분**　[세션 상태 우선순위](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Sources/CodeRim/Notch/ClaudeSessionMonitor.swift#L143-L218), [중단 레코드 판정](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Rust/bridge/src/claude_notch_tail.rs#L94-L164), [제목 증분 판독](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Rust/bridge/src/claude_title_cursor.rs), [활성 하위 작업 추적](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Rust/bridge/src/claude_subagents.rs)을 [현재 활동 판독기](../../../rust/crates/runtime/src/activity.rs#L251)에 맞춘다. 상태 결정의 일부는 원격의 Swift 코드에 있으므로 Rust 파일 하나만 옮기면 동작이 누락된다.

임시 세션의 등록 상태를 3초 전으로 설정했다. 같은 세션의 로그에 명시적 완료 이벤트와 사용자 제목 `Project review`를 넣었다. 아래는 앱을 구동하는 판독 단계에서 관찰한 값이다.

| 등록 상태 | 완료 이벤트 | Swift·원격 | 현재 Preview |
|---|---|---|---|
| 작업 중 | 0.4초 전 | 종료 후 유휴 | 작업 중 |
| 입력 대기 | 0.4초 전 | 종료 후 유휴 | 입력 대기 |
| 작업 중 또는 입력 대기 | 9초 전 | 등록 상태 유지 | 등록 상태 유지 |
| 등록 상태 없음 | 0.4초 또는 9초 전 | 종료 후 유휴 | 완료 |

원격과 Swift는 사용자 제목을 표시했고, 현재 판독기는 등록 이름 `qa-3d`를 유지했다. 현재 앱은 등록 상태를 모를 때만 로그를 확인한다. 등록 상태보다 나중에 기록된 명시적 종료만 기존 상태를 끝낼 수 있도록 하고, 파일 수정 시각이나 이전 작업의 완료 때문에 새 입력 대기가 풀리지 않게 한다.

중단 문구도 별도 검사했다. `[Request interrupted by user]`가 문자열이면 양쪽 모두 진행을 끝냈다. 같은 문구가 배열의 첫 블록이나 두 번째 블록이면 현재 앱은 두 경우 모두 작업 중으로 분류했다. `[Request interrupted for maintenance]`라는 유사한 일반 문자열은 반대로 중단으로 분류했다. 원격은 세 경우를 모두 구분했다.

- **우선 적용**　문자열·배열에서 정확한 사용자 중단 접두어를 확인한다. 원격의 `finished`에는 중단도 포함된다. 현재 앱은 `Stopped`를 유지해 중단에 완료 알림을 보내지 않는다. 이전 종료·새 입력 대기·명시적 완료·중복 재검사를 한 시나리오로 검증한다.
- **그다음**　사용자 지정 제목, 자동 제목, 등록 이름 순으로 표시한다. 동시 등록은 최신 유효 항목을 고르고 부모가 작업 중일 때만 활성 하위 작업을 표시한다. 통계에 저장된 하위 작업 수와 실시간 작업 행을 따로 관리하고 공유 보호와 세션명 숨김을 적용한다.
- **검증 자산**　원격의 [Claude 모니터 비교](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Scripts/rust_migration/claude-monitor-poll/check.py)는 호스트별 240개 시점을 대조한다. 제목 변경, 중간 줄, 파일 대체, 자식 작업 종료·재시작을 다루며 이번에 재실행해 통과했다.

## 2. 노치와 화면 전환 검증

**가장 재사용 가치가 높은 자산은 측정 도구다.** [현재 AppKit 검사](../../../rust/platform/macos/src/native/smoke/notch/matrix.rs)와 [기존 스프링 비교](../macOS-restoration/reference/README.md)에 아래 사례를 추가한다.

| 원격 자산 | 현재 앱에 적용하는 방법 |
|---|---|
| [SwiftUI 프레임 시계](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Scripts/rust_migration/notch-animation/ClockedNotchProbe.swift)와 [비교기](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Scripts/rust_migration/notch-animation/compare.swift) | 시작, 진입, 메뉴 고정, 고정 해제·접기, 일시 펼침 중 항상 표시 전환을 각각 같은 17개 시점에서 비교한다. Swift는 시험용 렌더링 시계, Rust는 `present_frame`에 같은 시간을 넣는다. 윤곽·로고 노출·링 위치·입력 가능 영역을 함께 본다. |
| [화면 반복 캡처](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Scripts/rust_migration/ui_comparison/pixels.py#L96-L123) | 같은 실행 파일을 두 번 그려 회전 표시처럼 자체적으로 달라지는 영역을 찾는다. 같은 앱의 고정 화면은 픽셀 단위로, 다른 렌더러 사이에서는 공통 요소의 기준선과 경계·클릭 영역으로 비교한다. |
| [창별 예약과 취소](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Rust/bridge/src/notch_interaction.rs#L152) | 접기 예약 후 재진입, 연속 일시 펼침, 메뉴 열림 중 화면 이동, 예약 중 닫았다 다시 열기를 재생한다. [현재 입력 처리](../../../rust/platform/macos/src/native/notch/input.rs#L80)의 지연 콜백이 새 창을 닫지 않는지 확인한다. |
| [카드 높이와 세션 수](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Rust/bridge/src/card_layout.rs), [커서](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Scripts/rust_migration/notch-cursor/check.py), [배치](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Scripts/rust_migration/window-placement/check.py) | 시험 입력과 원본의 기대값을 활용한다. 현재 카드의 한글 줄바꿈·스크롤·추가 조작은 유지하고 첫 화면에 표시되는 정보, 이동 경계와 잘림을 점검한다. |

원격 프레임 시험의 `reduceMotion` 주입은 [창의 화면 가장자리 전환](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Sources/CodeRim/Notch/NotchWindowController.swift#L674)에 사용된다. [SwiftUI 본체](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Sources/CodeRim/Notch/NotchRootView.swift#L5)는 별도 환경값을 읽는다. [이전 85프레임 기록](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Documentation/RustMigration/verification/2026-11-27/macos-notch-animation.json)은 `f440a9d0`의 과거 결과다. 이번 검토에서는 화면 주사율이나 프레임 누락을 실측하지 않았다. 일반 모션과 동작 줄이기, 실제 60·120Hz 표시는 각각 점검해야 한다.

### 직접 비교한 페이지 수용량과 펼친 길이

원격의 [뷰포트 시험](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Scripts/rust_migration/notch-viewport/check.py)을 임시 복사해 크기와 서비스 수를 통일했다. 공개 Swift 기준 `14c332b3`과 현재 공통 기준의 `Sources/CodeRim` 사이에는 변경이 없다. 공개 Swift, 원격 Swift 경로, 원격 Rust 연동 경로에서 기대값이 일치한 다음 [현재 레이아웃](../../../rust/platform/macos/src/layout.rs#L260)과 대조했다.

- 좌·우·하·상·카메라가 있는 상단의 5가지 배치에 크기 80·100·125%, 가용 축 길이 14종, 서비스 1·2·3·4·5·10·70개를 적용했다. 가용 길이는 720~2,560pt이며 메뉴 막대와 Dock을 뺀 영역의 차이는 배제했다.
- **1,470개 모두 한 페이지에 들어가는 수가 일치했다.** 펼친 길이는 0.01pt 허용치에서 1,386개가 일치했다. 다른 84개는 카메라가 있는 상단에서 서비스 1~3개를 표시한 80%와 125% 크기다. [전체 입력과 계산 결과](notch.csv)에 양쪽 값을 기록했다.
- 카메라를 216×38pt로 가정했다. [원격의 최소 폭](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Sources/CodeRim/Notch/NotchViewModel.swift#L226-L235)은 카메라 폭과 양끝 여백에 배율을 함께 적용한다. 현재 앱은 물리 카메라 폭을 고정하고 여백을 조정한다. 실물 카메라를 덮는 최소 폭을 지키면서 시각적 여백을 조정하는 편을 권한다.

| 상단 화면 폭 1,440pt, 서비스 2개 | Swift·원격 | 현재 Preview | 차이 |
|---|---:|---:|---:|
| 작게 | 220.21pt | 263.41pt | +43.20pt |
| 중간 | 275.27pt | 275.27pt | 0pt |
| 크게 | 344.09pt | 290.09pt | −54.00pt |

이 수치는 논리 좌표에서 계산한 노치 몸체 길이다. 카드 폭, 실제 화면 픽셀과 링 중심 오차는 별도 지표다.

## 3. 이전 대화 검색

[원격 검색기](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Rust/bridge/src/analytics_search.rs#L150-L185)는 Foundation의 지역화 문자열 비교를 쓴다. [현재 검색기](../../../rust/crates/runtime/src/activity/catalog.rs#L80)는 소문자 변환 후 부분 문자열을 비교한다. [이전 대화 목록](../../../rust/apps/desktop/src/engine/view/dashboard/tables.rs#L480)으로 가는 두 검색 함수를 임시 테스트로 직접 호출했다. 제목 외의 검색 대상은 일치하지 않게 만들고 날짜를 제외했다.

| 입력 제목과 검색어 | 원격 | 현재 |
|---|---|---|
| `가격 분석`의 분해된 한글을 `가격`으로 검색 | 찾음 | 누락 |
| `Café notes`의 결합 악센트를 `café`로 검색 | 찾음 | 누락 |
| `Résumé review`를 `resume`으로 검색 | 찾음 | 누락 |
| `CodeRim`을 `coderim`으로, `한도 분석`을 `분석`으로 검색 | 둘 다 찾음 | 둘 다 찾음 |
| `ＡＰＩ limit`을 `api`로, `Alpha`를 `Beta`로 검색 | 둘 다 미일치 | 둘 다 미일치 |

**권고**　macOS에서는 대화 제목과 사용자에게 보이는 이름에 같은 지역화 비교를 적용한다. 저장된 원문과 식별자는 유지한다. 공통 계층에서 유니코드 정규화만 적용하면 한글·결합 문자 두 사례는 다룰 수 있어도 악센트 생략은 따로 처리해야 한다. [사용량 데이터 필터](../../../rust/crates/storage/src/query.rs#L460)도 함께 확인해 목록과 차트에서 서로 다른 결과가 나오지 않도록 한다. 비공개 제목은 검색 대상에서도 제외한다.

원격은 일치한 전체 개수를 세면서 화면에 필요한 행만 유지한다. 현재 이전 대화 목록은 모든 일치를 모은 뒤 페이지를 선택한다. 대화가 많을 때는 총개수와 요청 페이지를 함께 구하는 방식, 첫 다섯 항목만 필요한 표에는 [부분 정렬](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Rust/bridge/src/analytics_chart.rs#L95-L157)을 검토할 만하다. 전체 목록이 필요한 분석에서는 기존 정렬을 유지한다. 개선 효과는 대규모 입력에서 별도 측정해야 한다.

## 4. 계속 기록 중인 대용량 로그

[현재 수집기](../../../rust/crates/storage/src/collect.rs#L534)는 저장 직전 원본 상태가 달라졌으면 해당 트랜잭션을 취소한다. [일반 갱신](../../../rust/crates/runtime/src/history.rs#L197)은 그 파일만 보류하고 다음 파일로 넘어간다. 원격은 [macOS 스냅샷](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Rust/bridge/src/source_read_snapshot.rs#L87-L114)으로 읽기 전용 복제본을 열어 처음 본 내용을 고정한다. [기본 128MiB 예산의 절반](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Sources/CodeRim/Sources/CodexUsageCollector.swift#L484)을 넘는 변경 파일에 시도하며 [보관 수는 최대 4개](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Sources/CodeRim/Sources/SourceIntegrityReader.swift#L231-L247)다.

**합성 실험**　69,201,493바이트로 시작해 사용량 한 줄과 빈 JSON 두 줄을 세 번에 걸쳐 추가했다. 현재 수집기의 첫 배치 커밋 직전에 매번 변경을 일으키면 3회 모두 `SourceChanged`로 보류됐다. 쓰기를 멈춘 다음 검사에서 이벤트 2개, 1,350토큰을 정상 반영했다. 원격의 복제본 판독기에 같은 바이트를 넣었을 때 원본이 69,201,768바이트로 늘어나도 복제본은 시작 시점과 바이트 단위로 일치했다. 원격의 전체 DB 반영 속도는 이 실험에서 측정하지 않았다.

**권고**　큰 파일에서 재시도가 잦을 때만 복제본 판독을 고려한다. 원본 세대와 검증 지점을 함께 저장하고, 다음 검사에서 추가분과 앞부분 변경을 구별한다. 축소·교체·취소·삭제 시 보류 상태를 폐기한다. 복제가 불가능한 볼륨에서는 현재 경로를 사용한다. [장시간 수집 시험](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Scripts/rust_migration/check_macos_collection_soak.py)으로 쓰기 중 반영 지연, 재시도 횟수, 중복 및 최종 합계를 비교한 후 적용한다.

## 유지할 현재 동작과 후속 검증

- **노치**　[원격 윤곽](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Rust/bridge/src/notch_path.rs#L173)과 [현재 윤곽](../../../rust/platform/macos/src/layout.rs#L503)은 접힘 막바지에 모서리를 먼저 확보한다. 현행 AppKit 그리기와 클릭 영역을 함께 유지한다. 이전의 고정 높이식으로 다국어 카드와 스크롤을 대체하지 않는다.
- **알림**　[원격 알림](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Sources/CodeRim/Notch/ThresholdNotifier.swift#L67-L75)은 79%에서 100%로 오르면 두 임계치를 각각 전달할 수 있다. [현재의 한 번 알림](../../../rust/apps/desktop/src/engine/tests/recovery_alerts/thresholds.rs#L59)을 유지한다.
- **플랫폼 시험**　Windows에서는 [캡처 대상 창을 확인하는 비교 방식](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Documentation/RustMigration/UI_COMPARISON.md#packaged-windows-screens)을, iPhone에서는 [한 컴퓨터를 해제한 뒤 남은 기기의 메뉴를 다시 여는 시나리오](https://github.com/dlfkdLR/CodeRim/commit/32f50b11)를 보완 후보로 둔다. [현재 iPhone 테스트](../../../rust/apple/Tests/PhoneUITests.swift#L74)는 연결 해제 직후 로그아웃한다. 이번에는 해당 플랫폼을 실행하지 않았다.

## 증거의 범위

변경하지 않은 원격 소스를 새 빌드 경로에서 검사해 Rust 브리지 단위 145개와 사용량 정규화 5개가 통과했다. 별도 원격 도구에서 페이지와 표시 3,962행, 카드 배치 12,000건, 텍스트 높이 456건, 포인터 2,368건, 창 배치 2,020건 및 Claude 상태 240개 시점이 각 도구의 Swift 기준과 일치했다. 이는 원격이 보존한 동작을 확인한 결과다. 현재 Preview와 직접 대조한 범위는 위의 1,470개 배치, 검색, 상태 판독과 파일 변경 실험이다.

실행한 검사는 격리된 소스 사본·임시 폴더·합성 자료만 사용했다. 현재 제품 코드, Git 인덱스와 설치된 앱을 변경하지 않았다. 실제 로그인, 화면의 물리적 가림, 배너 전달, 운영 데이터와 원격의 전체 앱 빌드는 검증 범위에 포함하지 않았다.
