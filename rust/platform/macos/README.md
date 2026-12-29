# macOS 데스크톱

`coderim-macos`는 Rust와 objc2로 AppKit을 구동한다. [데스크톱 엔진](../../apps/desktop/)이 수집, 보관, 계정 연결과 알림 대상을 소유한다. 이 크레이트는 [공통 화면 모델](../../crates/presentation/)을 표시하고 사용자가 선택한 동작을 엔진에 전달한다.

## 경계와 종료

- `run`은 프로세스 메인 스레드에서 호출한다. Cocoa 객체는 이 스레드에만 남고 채널을 통해 `DesktopState`와 `DesktopAction`만 교환한다. 종료, 채널 단절, 창 정리 후에도 엔진에는 종료 동작을 한 번 보낸다.
- `native/mod.rs`는 메뉴와 단축키, 화면 변경, 기존 `coderim-preview://usage`와 [위젯 링크](../../crates/presentation/src/widget.rs)를 처리한다. 위젯은 `overview`, `limits`, `today`, `history` 중 한 화면과 카탈로그 ID만 지정한다. [엔진](../../apps/desktop/src/engine/widget.rs)이 연결·삭제·보호 상태를 확인한 다음 화면을 선택한다. `links.rs`가 별도로 외부 링크의 스킴, 대상과 경로를 다시 확인한다.
- `native/brand.rs`는 공통 목록에서 확인한 ID로 번들 안의 SVG를 읽는다. 앱에서는 사용량 화면, 제공업체 목록과 펼친 링에서 같은 로고를 사용한다. 번들이 없는 Cargo 예제에서는 링 안에 숫자를 표시한다.
- `layout.rs`와 `native/notch.rs`가 화면 가장자리, 드래그, 배율과 페이지별 링을 계산한다. 펼쳐진 패널은 현재 앱의 포커스를 유지한다. 링을 누르면 그 서비스만 갱신하며, 계정·설정·전체 갱신은 별도 버튼으로 실행한다. 고정은 현재 세션에만 적용된다.
- 설정의 제공업체와 사용량 화면에서 `⌘F`로 검색어를 선택한다. 사용량이 갱신되거나 창 크기가 바뀌어도 입력 중인 텍스트와 커서 위치, 같은 작업 버튼의 키보드 포커스를 유지한다.
- 설정의 본문은 AppKit의 선호 글자 크기에 맞춰 최대 150%까지 확대한다. 긴 이름과 차트 제목은 줄을 바꾸고 상태 메시지는 세 줄까지 표시한다. 노치에서 생략된 내용과 상태 메시지의 전문은 툴팁과 접근성 라벨로 읽을 수 있다.
- `native/services.rs`와 [HostServices.swift](../../apple/Mac/HostServices.swift)가 WidgetKit 갱신, SMAppService, Sparkle 호출을 연결한다. Swift 호스트가 없는 Cargo 실행본은 설치 기능을 사용할 수 없다.
- **일반 → 업데이트**와 상태 메뉴에서 Sparkle 자동 확인과 자동 다운로드 및 설치를 바꿀 수 있다. 수동 확인도 지원한다. [빌드와 피드 구성](../../apple/README.md)을 참고한다.

## 설정과 활동 이동

[기능 목록](../../../Documentation/RustRewrite/features.md)의 다음 동작은 [공통 엔진 검사](../../apps/desktop/src/engine/tests/session_jumps.rs)와 [AppKit 검사](src/native/smoke.rs)로 구분해서 확인한다.

- **UI02** [기존 설정 창](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsWindowController.swift)처럼 메뉴의 설정은 창에 남아 있는 제공업체 상세와 검색어를 보존한다. 창이 없을 때 앱 다시 열기는 사용량을 선택한다. 사용량 단축키와 위젯 링크는 사용량을 명시적으로 선택한다.
- **S01·S02·UI06** [공통 표시 규칙](../../crates/presentation/src/activity.rs)에서 입력 대기가 작업 중보다 우선한다. 모션을 줄이면 1/4원과 원으로 구별한다. 접혀 있거나 표시 중인 서비스가 모두 유휴 상태일 때 작업 표시를 위한 타이머는 실행되지 않는다.
- **S04** [기존 세션 행 검사](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/Notch/SessionFocusTests.swift)에 맞춰 상위 대화 아래에 하위 행과 개별 이동 동작을 유지한다. 합산은 [활동 수집기](../../crates/runtime/src/activity.rs)에서만 수행한다. 보이지 않는 상위 대화의 제목은 작업 수나 알림에 포함하지 않는다.
- **N09** [기존 완료 검사](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Tests/CodeRimTests/Notch/SessionCompletionTests.swift)의 `testWaitingToIdleIsSilent`를 따른다. 작업 중이나 압축 중에서 입력 대기 또는 완료로 바뀔 때만 알린다. 대기에서 곧바로 완료되면 다시 알리지 않는다. 하위 에이전트의 소리는 기본으로 꺼져 있다. [소리 선택](src/chime.rs)은 사용자, 컴퓨터, 시스템의 Library/Sounds 순서로 같은 이름을 찾는다. 선택한 파일이 없으면 완료음 Glass와 입력 대기음 Funk를 시도한다. [알림 전달](src/native/notifications.rs)에서는 소리와 배너 권한이 독립적이다. Swift에서 가져온 설정에는 작업 배너를 자동으로 켜지 않는다.
- **S06** [기존 이동 규칙](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/SessionFocus.swift)에 따라 Codex는 검증된 대화 링크를 우선한다. Claude 행이나 알림을 선택할 때에만 [실행 중인 앱](src/native/focus.rs)을 찾는다. 같은 사용자, 프로세스 생성 시각과 부모 관계를 확인하고 전면 전환을 확인하지 못하면 사용량에서 선택한 세션을 보여 준다. 명시적 이동에서만 [탭 선택](src/native/focus/tab.rs)을 시도한다. Terminal·iTerm2는 같은 TTY, Ghostty는 유일하게 일치하는 작업 폴더를 요구한다. 자동화 거절이나 모호한 일치로 무관한 탭을 선택하지 않는다.

합성 검사에서는 테스트 프로세스만 조회하고 다른 앱으로 포커스를 옮기지 않는다. [M4.7](../../../Documentation/RustRewrite/acceptance.md)의 실제 알림 전달, 소리 및 앱 활성화는 격리된 시험 기기의 별도 확인 항목이다.

## 확인 방법

`rust`에서 다음 명령을 실행한다. 예제에는 macOS 그래픽 세션이 필요하다. 임의의 다른 창이나 마우스에 이벤트를 주입하지 않는다.

```sh
cargo test --locked -p coderim-macos
cargo test --locked -p coderim-presentation -p coderim-runtime -p coderim-desktop --lib --bins
cargo run --locked -p coderim-desktop -- --self-test
cargo run --locked -p coderim-macos --example lifecycle -- --self-test
cargo run --locked -p coderim-macos --example lifecycle
cargo run --locked -p coderim-macos --example flow
```

`--self-test`는 합성 데이터로 상태 메뉴, 네 방향, 호버, 업데이트 설정, VoiceOver 라벨과 누르기 동작, 입력 필드, QR, 차트, 세션 목록을 검사한다. 6개 섹션을 464×380부터 884×576까지 다섯 가지 창 크기에서 확인한다. 테스트 창 안에서만 글자를 확대하고 스크롤 막대 표시 방식을 바꿔 마지막 버튼까지 접근되는지 검사한다. 한글 검색어와 커서 위치를 필드 편집기에 설정해 다시 그리기 후에도 유지되는지 확인한다. 실제 입력기의 조합 과정은 별도 수동 확인 대상이다.

`CODERIM_MACOS_TEST_CAPTURE_DIR`을 새 디렉터리로 설정하면 테스트 중 앱 자체의 뷰만 PNG로 저장한다. 알림 권한을 요청하거나 소리를 재생하지 않는다. `lifecycle`은 실제 실행 루프의 종료를 검사한다.

[패키지 검증](../../apple/README.md)은 `--self-test-flow`로 엔진과 네이티브 버튼을 함께 검사한다. 30개 동작 중 서비스와 기간을 바꾸고, 30일 메시지·도구·스킬·토큰 차트를 차례로 선택한 다음, 프로젝트·세션 상세와 7일 차트의 마지막 막대를 연다. 지표를 바꿀 때 차트 전체가 보이는지, 큰 글씨에서 네 합계의 자릿수와 18개 선택 영역이 겹치지 않는지 확인한다. 생성 경로에는 기존 파일이 없어야 한다.

`--self-test-layout <새-경로>`는 실제 엔진에서 6개 섹션, 4개 크기, 한국어·영어, 밝은 화면·어두운 화면, 100·150% 조합 192개를 검사한다. 첫 사용과 로그인 60개, 서비스·탐색·분석 224개, 창 외곽 크기 기준 137개를 추가 검사한다. 기록이 비어 있는 구간을 선택하면 화면 안내와 접근성 라벨이 일치하고 구간 선택 해제 버튼이 하나만 있는지도 확인한다. 창과 화면 전환, 상태 변경은 각 100회 측정한다. 노치는 `--self-test`에서 4개 변, 3개 크기, 조작부 배치 3개, 동작 줄이기 켬·끔과 서비스 수별 숨김·호버·항상 표시를 검사한다. 시뮬레이션과 AX 라벨 검사는 스크린 리더의 실제 발화, 서로 다른 배율의 물리 모니터, 로그인 후 자동 실행, 실계정 전환 검증을 대신할 수 없다.
