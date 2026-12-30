# 기존 기능 검토표

[검토 안내와 신규 제안](README.md) · [구조와 데이터 흐름](architecture.md) · [제공업체별 검토](providers.md)

기준은 `6ae4bb71`이다. **결정** 칸의 `—`는 미정이다. `유지`, `개선`, `제거`, `보류` 중 하나를 적고, **메모**에 대상 플랫폼과 바꿀 동작을 쓴다. 한 행에서 일부만 바꾸려면 ID 뒤에 a, b를 붙여 나눈다. 새 기능은 [추가 제안 표](README.md#new)에 기록한다.

**Mac**은 macOS, **Win**은 Windows, **양쪽**은 두 데스크톱을 가리킨다. 양쪽 표기는 기능의 존재를 뜻한다. 옵션, 데이터 원본, 로그인 방법까지 일치한다는 뜻은 아니다. 기본값은 따로 표시한 경우에만 Mac의 신규 설정 기준이다.

<a id="shell"></a>
## 1. 시작과 설정

[Mac 메뉴](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/StatusItemController.swift) · [설정 탐색](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsNavigation.swift) · [General](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/GeneralSettingsView.swift) · [Win 앱](../../Windows/src/CodeRim.Windows/)

| ID | 기능 | 범위 | 지금 사용자가 할 수 있는 일 | 결정 | 메모 |
|---|---|---|---|---|---|
| UI01 | 상주 앱 | 양쪽 | 메뉴 막대·트레이에서 사용량, 노치 표시, 설정, 업데이트, 종료에 접근한다. | — | |
| UI02 | 설정 탐색 | 양쪽 | General, Usage, Providers, Notch, Diagnostics, Information과 제공업체 상세 사이를 이동한다. Mac은 창을 닫아도 현재 선택을 유지한다. | — | |
| UI03 | 로그인 시 실행 | 양쪽 | 자동 시작을 설정한다. Mac은 OS 승인이 필요하면 로그인 항목 설정으로 안내한다. | — | |
| UI04 | 새로고침 | 양쪽 | 자동·주기·수동 모드를 고른다. Mac 자동은 파일 변경과 1분 보조 검사, 고정 주기는 30초 또는 1·2·5·15·30분이다. 활동 감시 주기는 별개다. | — | |
| UI05 | 숫자와 달력 | 양쪽 | 주 시작일 월·일, 축약·상세 숫자, 캐시 입력과 마지막 갱신 시각 표시를 고른다. | — | |
| UI06 | 접근성과 외관 | 양쪽 | 시스템 외관과 모션 설정을 반영한다. Mac은 VoiceOver·키보드 조작, Win은 고대비·앱 모션 설정도 점검 대상이다. | — | |
| UI07 | 앱 정보 | 양쪽 | 버전과 프로젝트 정보를 확인한다. Mac은 빌드 번호, 릴리스, 라이선스 링크도 제공한다. | — | |

<a id="notch"></a>
## 2. 화면 가장자리 노치와 알림

[기본값](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/AppPreferences.swift) · [설정 항목](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/NotchSettingsView.swift) · [동작과 배치](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift) · [Windows 동작](../WINDOWS.ko.md)

| ID | 기능 | 범위 | 현재 동작 | 결정 | 메모 |
|---|---|---|---|---|---|
| N01 | 펼침과 숨김 | 양쪽 | 포인터 접근 시 펼침, 항상 표시, 숨김을 지원한다. 숨겨도 연결한 서비스의 한도 조회와 설정 진입은 유지된다. | — | |
| N02 | 위치와 크기 | 양쪽 | 네 방향, 모니터 배치에 따른 위치 조정, 세 가지 크기를 지원한다. Mac 기본은 오른쪽·중간·호버다. | — | |
| N03 | 위치 조절 | 양쪽 | Mac은 Option, Win은 Alt를 누른 채 드래그한다. 중앙 복귀, 컨트롤 자동·위·아래 배치를 제공한다. | — | |
| N04 | 서비스별 링 | 양쪽 | 연결 순서를 조정하고 대표 한도와 상태를 표시한다. 펼친 카드에서 요금제, 여러 기간, 초기화 시각을 본다. | — | |
| N05 | 링 외관 | 양쪽 | 사용량별 색, 고정색, 그라데이션을 고른다. Mac에서 그라데이션 움직임은 기본 꺼짐이다. | — | |
| N06 | 수치 표시 | 양쪽 | 사용률과 잔여율을 전환한다. 초기화 시각 형식과 사용 속도 표시도 선택한다. | — | |
| N07 | 빠른 조작 | 양쪽 | 새로고침, 계정 메뉴, 설정·Usage 이동을 제공한다. 제공업체에 따라 연결 설정이 열린다. | — | |
| N08 | 한도 알림 | 양쪽 | 80%와 100% 도달을 알린다. Mac은 제공업체별 음소거도 지원한다. | — | |
| N09 | 작업 종료 알림 | 양쪽 | 완료 시 노치를 잠시 펼치고 완료·입력 대기 소리를 구분한다. Mac에서 하위 에이전트 종료음은 기본 꺼짐이다. | — | |

<a id="activity"></a>
## 3. 작업과 세션 활동

[감시기 등록](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift) · [세션 이동](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/SessionFocus.swift) · [Win 활동 처리](../../Windows/src/CodeRim.Core/Services/ActivityReader.cs)

| ID | 기능 | 범위 | 현재 동작 | 결정 | 메모 |
|---|---|---|---|---|---|
| S01 | Codex 활동 | 양쪽 | 턴 시작·완료·중단 등 근거를 읽어 진행 상태를 표시한다. 파일 수정만으로 작업 중이라고 판단하지 않는다. | — | |
| S02 | Claude 활동 | 양쪽 | 세션 등록 정보, 프로세스 생존 여부, 대화 이벤트로 작업·대기를 구분한다. | — | |
| S03 | OpenCode 활동 | Mac | Go 링의 감시기가 로컬 DB에서 답변 완료·컨텍스트 압축을 읽는다. 상세 토큰 집계 대상에는 포함되지 않는다. | — | |
| S04 | 세션 계층 | 양쪽 | 상위 대화와 하위 에이전트 관계를 보여 준다. Mac 노치는 하위 토큰을 상위 대화에 한 번만 합산한다. | — | |
| S05 | 추가 상태 표시 | 양쪽 | 상태 미상 작업을 표시할 수 있다. Mac은 상위 대화에 토큰 수를 표시하고, Win에는 대화별 토큰과 작업 시간 토글도 있다. | — | |
| S06 | 세션으로 이동 | 양쪽 | 세션 행이나 완료 알림에서 대상 대화·앱으로 이동한다. Win은 활성화가 어려우면 로컬 세션 목록으로 이동한다. | — | |
| S07 | 원격·보관 목록 | 양쪽 | Codex 목록의 출처와 보관 상태를 구분한다. 로컬 상세 기록이 없는 항목은 차트에 합산하지 않는다. | — | |

<a id="providers"></a>
## 4. 제공업체 연결과 한도

[70개 항목](providers.md) · [연결 흐름](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderConnector.swift) · [한도 저장소](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchUsageStore.swift) · [Claude 연동](../CLAUDE.ko.md)

| ID | 기능 | 범위 | 현재 동작 | 결정 | 메모 |
|---|---|---|---|---|---|
| P01 | 검색·추가 | 양쪽 | Providers에서 서비스를 검색·선택하고 연결을 시작한다. Mac은 로그인 감지, 취소, 재시도를 지원한다. | — | |
| P02 | 로그인 재사용 | 양쪽 | 서비스에 따라 공식 앱·CLI 로그인, 브라우저 세션, OAuth, 기기 코드 등을 이용한다. 지원하는 소스가 OS마다 다르다. | — | |
| P03 | 수동 설정 | 양쪽 | 키·세션·지역·엔드포인트·조직 등 서비스별 설정을 저장하고 갱신한다. 과금 가능 요청은 별도 허용 대상이다. | — | |
| P04 | 모니터링 해제 | 양쪽 | 제공업체를 제거하면 해당 조회와 내보내기를 중지한다. 원래 도구의 로그인, 저장 계정 삭제, 로컬 기록 삭제와 구분한다. | — | |
| P05 | Codex 한도 | 양쪽 | app-server에서 계정·요금제별 한도, 추가 제한, 초기화 시각, 크레딧을 읽는다. 구매나 초기화 실행은 제공하지 않는다. | — | |
| P06 | Claude 한도 | 양쪽 | status-line 연결 후 응답에 포함된 5시간·주간 등의 한도를 표시한다. 기존 설정 보존과 연결 해제를 지원한다. | — | |
| P07 | 단위와 상태 | 양쪽 | 백분율·개수·통화·크레딧·상태를 구별한다. 상한이 없으면 임의로 잔여율을 계산하지 않는다. | — | |
| P08 | 마지막 확인값 | 양쪽 | 허용된 일시 장애에서는 이전 값과 시각을 남긴다. 인증 만료·계정 교체·지원 중단과 구별한다. | — | |
| P09 | 한도 외 정보 | 양쪽 | Ollama Local의 모델·메모리, Azure OpenAI의 배포 확인, Wayfinder의 게이트웨이 상태 등 개별 지표를 표시한다. | — | |

<a id="accounts"></a>
## 5. 계정과 계정 히스토리

[계정 동작](../ACCOUNTS.ko.md) · [Mac 계정 처리](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Sources/CodeRim/Accounts) · [프로필](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41/Sources/CodeRim/Profile) · [Win 계정 처리](../../Windows/src/CodeRim.Windows/ViewModels/DashboardStore.NativeAccounts.cs)

| ID | 기능 | 범위 | 현재 동작 | 결정 | 메모 |
|---|---|---|---|---|---|
| A01 | 계정 보관 | 양쪽 | Codex·Claude 구독 계정을 추가·저장·목록에서 제거하고 현재 계정과 저장 계정을 구분한다. Mac은 서비스별 최대 12개다. | — | |
| A02 | Codex 수동 전환 | 양쪽 | 로그인 교체 전후에 신원을 확인한다. Mac은 지원 앱의 정상 종료·재실행, Win은 CLI 종료 확인과 검증 실패 시 복원을 수행한다. | — | |
| A03 | Claude 수동 전환 | 양쪽 | 기존 세션 종료를 확인하고 대상 계정으로 바꾼다. Mac은 실행 중인 세션을 강제로 중지하지 않는다. | — | |
| A04 | 전환 후 표시 | 양쪽 | 이전 계정의 한도·프로필과 늦게 도착한 응답을 분리한다. 이 기기의 토큰 기록은 유지한다. 한도에 따른 자동 전환은 없다. | — | |
| A05 | ChatGPT 계정 이력 | 양쪽 | 선택 시 Overview에서 현재 계정의 주·월·누적 합계와 기준일을 확인한다. Mac 기본은 꺼짐이며 해제하면 메모리 값을 비운다. | — | |

<a id="usage"></a>
## 6. 토큰 분석과 기록 관리

[사용량 규칙](../USAGE.ko.md) · [분석 화면](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsAnalytics.swift) · [상세 설정](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProviderSettingsView.swift) · [Win 분석](../../Windows/src/CodeRim.Windows/Views/UsagePane.SettingsAnalytics.cs)

| ID | 기능 | 범위 | 현재 동작 | 결정 | 메모 |
|---|---|---|---|---|---|
| U01 | 로컬 기록 수집 | 양쪽 | Codex의 일반·보관 기록과 Claude 프로젝트 로그를 구분해 추가분을 읽는다. 계정 전환 전후의 같은 기기 기록을 함께 본다. | — | |
| U02 | Overview | 양쪽 | 오늘·이번 주·이번 달·전체 합계를 본다. 로컬 기록과 선택적 계정 이력은 출처를 표시한다. | — | |
| U03 | 기간과 구간 선택 | 양쪽 | Settings의 Usage analytics에서 7일·30일 차트를 탐색한다. Mac은 전체 기간도 제공하며 기록 길이에 따라 월·연 단위로 묶인다. | — | |
| U04 | 토큰 구성 | 양쪽 | 입력, 캐시 입력, 출력, 전체를 구분한다. 캐시는 입력에 포함되며 중복 합산하지 않는다. | — | |
| U05 | 모델 분석 | 양쪽 | 모델별 비중·토큰, 구간별 추이, 개별 모델 상세와 가격 유무를 확인한다. | — | |
| U06 | 프로젝트 분석 | 양쪽 | 폴더 이름, 사용량 순위, 세션 수와 상세를 본다. 저장 시 전체 경로를 프로젝트 식별자로 변환한다. | — | |
| U07 | 세션 분석 | 양쪽 | 상위 세션, 모델별 사용량, 캐시, 활동 시각·기간과 에이전트 정보를 조회한다. | — | |
| U08 | 전체 채팅 검색 | Mac | 제목·날짜·ID로 검색한다. 상세 로그 없이 Codex 색인 합계만 남은 채팅은 별도 목록에서 보여 준다. | — | |
| U09 | 작업 유형 분석 | Mac | 대화·하위 에이전트·기타 구분, 추론·속도 등 로그에서 확인 가능한 활동 지표를 본다. | — | |
| U10 | API 환산 비용 | 양쪽 | 번들 가격표로 비용을 추정하며 미확인 가격은 부분 합계로 알린다. 두 앱의 설정에서 비용 추정은 Codex에 제공된다. 구독 청구액과 다르다. | — | |
| U11 | 이미지 메타데이터 | 양쪽 | Codex의 보존된 전체 세션 이미지 수를 표시한다. 선택한 차트 기간과 범위가 다르며 이미지 원본을 저장하지 않는다. | — | |
| U12 | 상세 표시 선택 | 양쪽 | 분석·프로젝트·세션 등을 설정한다. Codex의 추가 한도, 초기화 크레딧, 비용, 에이전트, 첨부 정보 표시도 선택한다. | — | |
| U13 | 데이터 상태 | 양쪽 | 소스와 로컬 데이터 위치를 확인한다. Mac은 파일 수, DB 크기, 가장 오래된 기록과 최신 기록도 표시한다. | — | |
| U14 | 재집계 | 양쪽 | 선택한 서비스의 원본을 다시 검사하고 통계를 재구성한다. 이전 삭제 기준은 유지한다. | — | |
| U15 | 로컬 기록 지우기 | 양쪽 | 확인 후 해당 제공업체의 통계를 지우고 과거 기록의 재유입을 막는다. 원본 로그는 보존한다. | — | |

<a id="companions"></a>
## 7. CLI와 데스크톱 위젯

[Mac 명령·종료 코드·JSON](../CLI_WIDGETS.ko.md) · [Win CLI](../../Windows/src/CodeRim.CLI/Program.cs) · [위젯 구성](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRimWidget/CodeRimWidget.swift)

| ID | 기능 | 범위 | 현재 동작 | 결정 | 메모 |
|---|---|---|---|---|---|
| C01 | CLI 설치 | 양쪽 | Mac은 Diagnostics에서 `~/.local/bin/coderim` 링크를 설치하고 Win MSI는 사용자 PATH에 명령을 추가한다. | — | |
| C02 | 사용량 조회 | 양쪽 | `usage`, `tokens`, `limits`, `path`와 제공업체·기간 선택을 제공한다. 앱이 저장한 마지막 측정값을 읽는다. | — | |
| C03 | 스크립트 연동 | 양쪽 | JSON 출력과 반복 조회를 지원한다. Mac은 watch에서 줄마다 JSON 문서 하나를 출력하며 종료 코드는 0·64·69로 구분한다. | — | |
| C04 | 터미널 표시 | Mac | `providers` 목록, 정렬된 한도 막대, 30일 추이, 색·너비, 별도 스냅샷 경로를 지원한다. | — | |
| C05 | Claude CLI 연동 | Win | `claude-connect`, `claude-status`, `claude-disconnect`로 상태 줄 연결을 관리한다. 세션 등록에는 `claude-session-start`를 쓴다. Mac은 별도 도우미를 포함한다. | — | |
| W01 | Usage 위젯 | Mac | 제공업체별 한도 막대, 잔여량, 초기화까지의 시간을 표시한다. | — | |
| W02 | History 위젯 | Mac | Codex·Claude의 일별 막대, 토큰 합계와 지원되는 예상 비용을 표시한다. | — | |
| W03 | Metric 위젯 | Mac | 자동 선택, 오늘 토큰·예상 비용, 30일 예상 비용, 크레딧 중 하나를 표시한다. | — | |
| W04 | Overview 위젯 | Mac | 로컬 토큰 또는 서비스의 한도·상태를 표시한다. 기존 위젯 ID와 선택값을 유지한다. | — | |
| W05 | 위젯별 설정과 갱신 | Mac | 개별 제공업체 선택, Usage 열기, 마지막 확인값과 만료 표시를 지원한다. 갱신 시점은 WidgetKit이 정한다. | — | |

<a id="mobile"></a>
## 8. iPhone과 릴레이

[컴퓨터 연결](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Services/MobileConnectionStore.swift) · [Win 연결](../../Windows/src/CodeRim.Windows/Services/MobileConnectionStore.cs) · [iOS 앱](../../iOS/CodeRimMobile/) · [릴레이](../../MobileRelay/src/) · [배포 조건](../IPHONE.ko.md)

| ID | 기능 | 범위 | 현재 동작 | 결정 | 메모 |
|---|---|---|---|---|---|
| M01 | 페어링 | 양쪽·iOS | 컴퓨터에서 5분 유효한 일회용 QR·코드를 발급하고 iPhone에서 스캔하거나 붙여넣는다. CodeRim 로그인은 없다. | — | |
| M02 | 기기별 공유 | 양쪽 | 기기명과 릴레이를 설정한다. 허용된 사용량과 작업 상태만 공유하며 제목 공유는 기본 꺼짐이다. | — | |
| M03 | 대시보드 | iOS | 컴퓨터를 추가·전환하고 제공업체를 골라 사용량·작업·오프라인 상태를 본다. 기기별 합계를 합치지 않는다. | — | |
| M04 | Live Activity | iOS | 잠금 화면·Dynamic Island에서 자동 시작, 수동 표시, 중지를 지원한다. 백그라운드 시작·갱신은 APNs 설정에 의존한다. | — | |
| M05 | 연결 해제와 삭제 | 양쪽·iOS | 데스크톱 공유 중지, 폰의 컴퓨터 제거, 릴레이 계정 삭제의 범위가 다르다. | — | |
| M06 | 동기화와 부하 관리 | 릴레이 | 기기별 마지막 스냅샷을 보관한다. 변경 전송, 주기적 생존 신호, 오래된 값 처리, 혼잡 시 간격 조정·신규 연결 제한을 적용한다. | — | |

<a id="ops"></a>
## 9. 진단, 설치, 업데이트와 웹

[Mac 배포](../RELEASING.ko.md) · [Win 설치](../../Windows/README.ko.md) · [기존 이름 호환](../REBRANDING.ko.md) · [사이트](../../website/README.ko.md)

| ID | 기능 | 범위 | 현재 동작 | 결정 | 메모 |
|---|---|---|---|---|---|
| D01 | 진단 | 양쪽 | 디버그 로그를 켜고 로그 폴더를 연다. 원문·인증 정보는 제외한다. Mac은 한도 조회 방식도 표시한다. | — | |
| D02 | Mac 설치·갱신 | Mac | Universal 앱, DMG·Homebrew, Sparkle 피드 자동·수동 확인, 업데이트 서명 검증을 지원한다. | — | |
| D03 | Windows 설치·갱신 | Win | x64·ARM64 사용자별 MSI, 트레이, 런타임 포함 설치, 검증 후 재시작·롤백, 이전 ZIP 경로를 지원한다. | — | |
| D04 | 구버전 이전 | 양쪽 | Mac의 CodexMeter 데이터·로그인 항목·CLI 링크와 Win의 기존 설치·업데이트 채널을 구분한다. | — | |
| D05 | 제품 웹사이트 | 웹 | 한영 전환, 테마, 플랫폼별 다운로드, 제공업체 검색·필터, UI 갤러리, CLI 예시와 문서 링크를 제공한다. | — | |
| D06 | 문서와 리소스 | 공통 | 한영 사용·개발 안내, 서비스별 연결 문서, 로고·가격표·라이선스 고지, 릴리스 노트를 관리한다. | — | |

[검토 안내로 돌아가기](README.md)
