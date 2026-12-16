# Rust migration verification

## 2026년 12월 16일 Relay 복구

**보호된 기기 행이 있는 저장소의 구버전 롤백은 차단한다.** iPhone의 삭제 요청에 구서버가 404를 반환한 검사는 이후 자동 정리를 다루지 않았다. 로컬 Miniflare에서 세션 소유자 또는 역할이 어긋난 복원본을 v2.1.41과 `0db2808b` 원본 Worker로 다시 열자 처음에는 기기가 남아 있었지만, 첫 전체 정리에서 각 버전이 4건 모두 삭제했다.

동일한 보호 패치를 적용한 JavaScript 전용 Worker와 Rust/Wasm Worker를 양방향으로 교대했다. 합성 사례 24건에서 SQLite를 총 96회 열어 무결성·외래 키·보호 표식을 확인했다. 로그아웃과 세션 만료 후에도 기기와 사용량을 보존했고, 소유자가 기기 또는 계정을 명시적으로 삭제한 뒤에도 다른 계정의 기록은 유지됐다. 같은 리비전에서 Wrangler 4.168.0으로 두 진입점을 각각 로컬 패키징했다. JS 전용 묶음은 Wasm 파일이 0개였고 기본 묶음은 1개였다. 패키징 결과물에도 같은 24건과 96회 검사를 적용해 통과했다. 실제 배포와 운영 환경 복구는 검증하지 않았다. [Relay 전환 절차](../../MobileRelay/migration/README.md#relay-recovery)

## 2026년 12월 1일 마이그레이션 현황

공개 기준은 데스크톱 v2.1.41(`14c332b3`)이다. 원격 백업 브랜치 `legacy/pre-rust-migration-v2.1.41`과 태그 `pre-rust-migration-v2.1.41-20261126`이 같은 커밋을 가리킨다. 개발·CI 대상은 `migration/full-rust`이며, 사용자가 최종 병합을 보류했다. 전체 이전과 검증은 진행 중이다. [기능별 비교 기준](BASELINE.md) · [아키텍처](ARCHITECTURE.md)

macOS·Windows·iOS의 기존 네이티브 화면과 운영체제 연동을 유지한다. 이관된 기능도 실제 호출 비용, 여러 플랫폼의 공유 여부, 데이터 호환성과 앱 전체 실측을 기준으로 다시 평가한다. 구현을 복원할 때에도 이전 후보의 UI 동작과 성능 개선을 함께 대조한다. [실행 주체와 재검토 순서](ARCHITECTURE.md#native-presentation-and-shared-engine)

| 범위 | 확인한 결과와 남은 항목 |
|---|---|
| macOS | 공개판과 `f0fc3120`을 같은 Mac에서 새 프로필로 다섯 쌍 실행했다. 첫 노치 표시 중앙값은 273.09→253.39ms, 같은 프로필 재실행은 283.70→274.49ms였다. 30초씩 세 쌍에서 유휴 CPU는 3.49→0.87%였다. 직전 측정에서는 방향이 반대였고 두 측정 모두 전원 어댑터를 사용했다. 공개판 소스와 후보의 노치·메뉴·설정 화면 14쌍 중 정지 화면 13쌍의 픽셀이 일치했다. 작업 중 화면의 108픽셀 차이는 회전 표시 안에 있었다. [실행·유휴 측정](verification/2026-12-01/macos-notch-hit-testing.json) · [직전 측정](verification/2026-12-01/macos-whole-app-c7edb083.json) · [화면 비교와 이미지](verification/2026-12-01/notch-and-menu-f0fc3120/comparison.json) |
| Windows | x64·ARM64의 실제 CLI와 설치본, SQLite 이력, 대시보드와 트레이 메뉴를 비교했다. `3f9f6990`의 첫 메뉴 화면 표시는 조건별로 결과가 달랐다. 호스팅된 Windows 11 ARM64에서는 공개판·후보·독립 제어창 모두 알림 아이콘 등록에 실패했다. x64 네이티브 CI는 Windows Server 2025이고, 별도 Windows 11 x64 데스크톱은 미검증이다. [첫 화면·스캔·파일 핸들](verification/2026-11-30/windows-3f9f-tray-scan-publication.json) · [ARM64 셸](verification/2026-11-30/windows-070bc-shell-control.json) |
| iPhone·Relay | iPhone 시뮬레이터에서 대시보드와 Live Activity를 비교했고 기기용 바이너리도 빌드했다. Relay는 로컬 workerd와 지속 SQLite로 요청·알람·복원을 확인했다. 실기기 배터리, 실제 APNs와 운영 서비스 검증은 남아 있다. [iPhone 데이터 수신](verification/2026-11-30/ios-snapshot-transport.json) · [Live Activity 그래픽](verification/2026-11-30/ios-shared-provider-artwork.json) · [Relay 알람과 저장 상태](verification/2026-11-30/relay-reading-freshness.json) |

계정 연결 범위는 공식 로그인·API 키·CodeRim 자체 저장소다. Ollama 키의 공백 교체 입력은 기존 키를 보존한다. Relay 복원 후 기기 ID가 SQLite 행과 다를 때는 기존 기록을 보존하고 재페어링을 요구한다. 예전 이름의 Mac 앱은 재실행 승인 후 기존 프로세스가 60초 안에 종료되지 않으면 대기를 중단한다. Windows의 네 경계 숫자는 부동소수점 값을 정확히 왕복하며, 실제 공개 설치본과 이전 .NET 소스 재빌드의 차이를 별도로 기록했다. [Ollama 키](MAC_OLLAMA_KEY.md) · [Mac 앱 이름 변경](verification/2026-11-30/macos-legacy-rename.json) · [Windows 숫자](WINDOWS_COMPANION_NUMBERS.md)

Windows에서는 공개판과 후보가 사용량 1,536건을 같은 화면에 표시했다. 30일 구간에서 막대를 선택한 뒤 창의 326,274픽셀을 비교해 x64와 ARM64 모두 차이가 없었다. x64는 실제 데스크톱에서도 일치했고 ARM64는 합성된 앱 창에서 확인했다. iPhone의 공급자 선택은 시뮬레이터 화면과 Relay에 저장한 요청 본문을 확인했다. [Windows 차트 화면 비교](verification/2026-11-30/windows-activity-period-buckets-native.json) · [Windows 사용량 복원·쓰기](verification/2026-11-30/windows-event-upsert-local.json) · [iPhone 공급자 선택](verification/2026-11-30/ios-preference-upload.json)

Windows SQLite의 읽기 경로를 Apple Silicon에서 .NET과 SQLite로 비교했다. 공개판·직전판·후보 각각에서 복원 상태 816개, 반환 이벤트 63,101개, 오류 151건이 일치했다. 이어 Windows x64와 ARM64의 네이티브 CI에서 복원 사례 71개씩을 실행해 두 아키텍처의 결과 해시가 모두 일치했다. Mac에서 iPhone으로 전송할 공급자 보고서는 세 시간대의 독립 검사에서 값과 표시 순서가 일치했고, 동률 세션의 순서는 공개판에서도 실행에 따라 달랐다. [Windows 읽기·롤백](verification/2026-12-01/windows-stored-event-read.json) · [Windows CLI의 큰 공급자 스냅샷](verification/2026-12-01/windows-cli-provider-stream.json) · [iPhone 보고서 전송·재시도](verification/2026-12-01/macos-mobile-provider-report.json)

iPhone에서 삭제를 확인하는 동안 Relay를 공개판으로 되돌리자 구서버가 새 삭제 요청에 404를 반환했고 두 컴퓨터와 사용량이 남았다. 공개판에서 새 Relay로 바뀐 경우에는 목록을 다시 받은 뒤 사용자가 고른 PC만 삭제됐다. 기존 서버에 명시적으로 삭제를 요청하려면 새로 받은 목록의 ID·이름·플랫폼과 실제 요청 경로가 선택한 기기 하나에 일치해야 한다. 구서버에서는 같은 세 값으로 재페어링한 기기를 식별할 수 없고 최종 조회와 삭제 사이에 기기가 바뀔 수 있다. [업그레이드·롤백 요청과 iPhone 화면](verification/2026-12-01/relay-removal-rollback.json) · [복원된 기기 및 사용량 보호](verification/2026-12-01/relay-confirmed-device-removal.json)

macOS 공개 설치본과 후보 앱에서 OpenRouter 설정 창을 열어 접힘·펼침 두 상태의 전체 접근성 트리가 일치하는 것을 확인했다. 폼 밖에서 달랐던 상태 설명과 키 안내를 복원했다. 1680×1120픽셀 중 접힘은 24,294개, 펼침은 121개가 달랐고 색상 채널 차이는 각각 최대 3과 2였다. 별도 재실행한 공개판끼리도 화면 값이 달라졌다. Fireworks에는 필수 계정 식별자를, Codebuff에는 저장 키로 조회할 수 있는 잔액을 안내한다. [공개판·후보 전체 창과 픽셀 비교](verification/2026-12-01/macos-openrouter-settings.json)

Codebuff 복원본에 두 키를 저장하면 공개판과 앞선 후보가 서로 다른 계정의 잔액(합성 계정 68과 92)을 표시했다. 저장된 이름 있는 키를 우선하고 인용 부호를 공개판과 같이 처리해, 아키텍처별 833개 설정 중 공개판이 요청한 632개 모두에서 요청과 표시가 일치했다. 공개판이 모르는 추가 키만 유효한 101개에서는 기존 CodeRim 호환 경로가 동작했다. 별도 프로세스에서 편집한 키와 다른 슬롯의 보존, 공개판 롤백도 확인했다. [계정 선택·화면·복원 및 조회 비용](verification/2026-12-01/macos-codebuff-saved-accounts.json)

복원한 macOS 설정에서 OpenAI 프로젝트, Azure 배포, AWS 리전 등 공급자 8곳의 실제 요청을 격리된 통신 계층에서 비교했다. 51개 설정 중 50개가 공개판과 같았다. 나머지 한 건은 CodeRim 자체 저장소의 이전 AWS 키를 지원하는 후보가 요청 두 건을 보낸 경우다. Bedrock에서 리전과 ID·서명 키를 각각 수정한 뒤 재시작·롤백해도 다른 슬롯의 값이 보존됐다. [프로필·요청·폼 비교와 Apple Silicon 검증](verification/2026-12-01/macos-restored-official-api-settings.json)

Windows 공급자 비용 날짜를 Rust에서 묶어 검증한 뒤, Apple Silicon의 .NET에서 1,024행을 처리하는 중앙값은 다른 날짜가 섞인 경우 공개판 1,033µs에서 후보 776µs로, 같은 날짜만 있는 경우 1,067µs에서 778µs로 줄었다. 10,000행의 관리 힙 할당은 7.49MB에서 4.11MB였다. 같은 날짜 10,000행에서는 직전 후보가 10.82ms로 새 후보의 11.18ms보다 빨랐다. 1년부터 9999년까지 유효한 모든 날짜와 무효 입력 259,981개를 검사했다. 512행 공급자 조회의 이전 CPU 측정은 별도 결과다. [날짜 검증·CLI 호환성과 크기별 측정](verification/2026-12-01/windows-provider-cost-dates.json) · [공급자 조회 측정](verification/2026-12-01/windows-provider-cost-history.json)

Windows Deepgram에서 선택한 프로젝트의 사용량을 Rust로 집계했다. Apple Silicon의 실제 .NET·Jint에서 192행 반복 조회의 CPU 중앙값은 직전 구현 8.67ms에서 2.41ms로, 관리 힙 할당은 1,065,104바이트에서 677,192바이트로 줄었다. 새 프로세스의 96행 첫 조회 CPU는 917→934ms였다. 독립 검사에서 입력 644개 중 527개는 7개 합계가 공개 JavaScript와 비트 단위로 같았고, 나머지 117개는 원본 스크립트로 처리했다. [요청·혼합 버전·메모리 한도 및 측정](verification/2026-12-01/windows-deepgram-usage-local.json)

Windows Crof 조회에서 잔액·잔여 요청·미국 중부 자정 리셋을 비교했다. Apple Silicon의 .NET에서 두 사용량 창을 만드는 중앙값은 공개판 2.51ms에서 깊이 제한을 적용한 후보 0.030ms로, 관리 힙 할당은 571,768바이트에서 23,504바이트로 줄었다. 공개판이 오류로 처리하는 중첩 응답도 Crof·Synthetic·Venice에서 같은 오류를 반환했다. 세 공급자의 로컬 실행 412개와 별도의 독립 입력 1,416개를 비교했다. [HTTP·표시·타임존·중첩 경계와 측정](verification/2026-12-01/windows-crof-quota.json)

Windows OpenRouter에서 같은 클라이언트가 합성 사용량 512행을 반복 조회했을 때, Apple Silicon .NET의 중앙값은 공개판 75.36ms에서 후보 60.97ms로 줄었고 관리 힙 할당은 7.13MB에서 6.36MB로 줄었다. 네 번마다 클라이언트를 바꾼 별도 측정에서는 후보 CPU 시간이 공개판보다 길었다. 단발 조회에서는 스크립트를 준비하지 않고, 반복 조회에 준비한 코드 두 개도 클라이언트를 닫으면 해제된다. 동시 계정 375개 상태의 값과 요청이 일치했다. [클라이언트 수명별 시간·할당·정확도](verification/2026-12-01/windows-script-execution.json)

Windows OpenRouter의 공식 사용 내역은 두 응답을 합쳐 16~1,280행인 일반 입력에서 Rust가 중복·비용·UTC 날짜를 처리한다. Apple Silicon의 .NET에서 공개판과 전체 조회 274개가 일치했다. 1,024행 조회의 CPU 중앙값은 19.94→4.80ms, 관리 힙 할당은 13.48→4.82MB였다. 스크립트로 처리한 1,536행에서는 CPU가 21.42→22.39ms였다. 업데이트 중 호스트와 라이브러리의 버전이 다른 조합을 포함한 독립 실행 3,172회에서도 표시값이 일치했다. [처리 범위·예외·버전 교차·측정](verification/2026-12-01/windows-openrouter-activity.json)

Windows x64와 ARM64에서는 각각 Crof 203개, Synthetic 106개, Venice 103개 입력이 공개판 비교 기준을 통과했다. OpenRouter는 아키텍처별로 전체 조회 274개와 라이브러리 버전 조합 5개를 비교했다. 공개판의 대용량 Venice 응답은 스크립트 메모리 상태에 따라 결과가 달라져 원래 상태와 요청 기록을 함께 남겼다. [아키텍처별 실제 측정과 CI 산출물 해시](verification/2026-12-01/windows-official-quota-native.json)

구버전 라이브러리에 선택한 공급자의 함수가 없으면 이미 받은 응답을 번들 스크립트로 읽는다. Apple Silicon의 .NET에서 실제 라이브러리 5개로 비교했을 때 직전 후보가 정상 조회를 오류로 표시하던 80건이 복구됐다. 수정본의 645회 조회와 555회 합성 HTTP 전송에서 공개판과의 차이 및 중복 요청이 없었다. [버전 조합과 동시 요청 검증](verification/2026-12-01/windows-quota-bridge-compat.json)

Windows ClinePass의 공식 키와 5시간·주간·월간 사용량 창을 복구했다. 공개판이 저장한 키를 교체하거나 삭제하면 같은 저장값이 바뀌며 롤백 직후에도 반영된다. Apple Silicon의 .NET에서 입력 195개가 공개판과 일치했다. 3개 창 반복 조회의 중앙값은 1.46→0.020ms였고 관리 힙 할당은 633,888→23,920바이트였다. [조회·설정·양방향 복원 검증](verification/2026-12-01/windows-clinepass-quota.json)

Windows 계정 설정에서 이전 후보가 잘못된 위치에 쓰던 공급자 11개의 API 키를 공개판과 같은 저장 항목에 연결했다. 이전 후보의 별도 키 삭제는 확인한 값에만 적용된다. OpenRouter 관리 키가 조회 도중 A→B→A로 바뀌는 12개 경우에 두 페이지가 모두 A에 속했고, 조회 시작 전 계정이 달라진 24개 경우에는 요청과 게시가 모두 0회였다. 별도 계정의 캐시 복원 100회는 모두 거부됐다. [설정·동시 변경·롤백 검증](verification/2026-12-01/windows-script-account-settings.json)

후속 커밋 `05915987`의 Windows x64·ARM64에서 각각 공개 MSI 설치부터 실패 복구·업데이트·공개판 재설치·제거까지 여섯 단계를 통과했다. 두 CPU의 MSI·MSIX 설정 화면에서 키 저장과 삭제, 잠금 실패 후 초안 보존을 확인했다. 각 CPU에서 70개 공급자와 합성 HTTP 13건을 실행했다. 계정이 바뀐 조회는 전송 전에 중단됐다. 모듈 검사에서는 별도 .NET 대조군에서만 `coreclr.dll`이 관측됐다. [설치·키 보존·CLI 모듈 실측](verification/2026-12-01/windows-account-and-packaging-native.json)

Windows x64·ARM64에서 각각 ClinePass 195개, Crof 203개, Synthetic 106개의 입력을 공개판과 비교했다. 현재 라이브러리와 구형 라이브러리 모두 결과가 같았다. Venice는 아키텍처별 103개 요청을 비교했고, 구형 라이브러리에서 대용량 입력 6개의 상태를 별도로 기록했다. ClinePass 반복 조회 중앙값은 x64에서 4.62→0.118ms, ARM64에서 3.65→0.120ms였다. [아키텍처별 요청·결과·측정값](verification/2026-12-01/windows-official-quota-versions-native.json)

기능 브랜치 `a63309ee`의 CI는 12개 작업 중 11개가 성공했다. macOS Intel 작업과 Windows x64·ARM64 패키지 설치, x64 DPAPI 재열기와 트레이 조작이 통과했다. Windows 11 ARM64에서는 공개판과 후보, 독립 제어창의 아이콘 등록이 모두 실패했고 전면 창은 CloudExperienceHost였다. [12개 작업 결과와 셸 반환값](verification/2026-12-01/a63309ee-hosted-jobs.json)

Windows MSI 검사에서 공개 단일 파일 CLI에 별도 CLR 모듈이 보일 것으로 가정한 단언이 두 아키텍처에서 실패했다. 실제 열거한 모듈은 x64 23개, ARM64 22개였다. 공개판의 목록을 그대로 기록하고 .NET 런타임 탐지는 별도 프레임워크 종속 실행 파일로 검증하도록 수정했다. [기존 CI 실패 지점과 대조 프로그램 검증](verification/2026-12-01/windows-hook-module-inspection.json) · [전체 12개 작업 결과](verification/2026-12-01/faed0c17-hosted-jobs.json)

제품 소스는 `f834a92a`에서 139,542줄이며 Rust 34,315줄(24.591%), Swift 50,554줄, C# 48,514줄이다. 공개판은 같은 범위에서 88,673줄이다. 이전 집계 범위에 여러 실행 파일이 참조하는 Rust 공용 파일을 한 번씩 더했다. 주석·빈 줄·파일 내 테스트·호환 구현도 줄 수에 포함된다. [언어별 수치와 이전 범위의 대조](verification/2026-12-01/product-source-census.json)

후속 `a63309ee`는 Windows x64·ARM64에서 MSI 설치·복구·롤백·제거와 MSIX 검사를 통과했다. 두 설치 형식 모두 12개 공급자의 31개 연결 필드를 확인했다. 공개판·후보의 WPF 화면 24쌍이 양쪽 창 캡처에서 픽셀 단위로 일치했다. x64에서는 실제 데스크톱에서도 24쌍이 일치했다. ClawRouter 반복 조회 중앙값은 x64에서 4.454→0.195ms, ARM64에서 5.358→0.235ms였다. [설치 항목·캡처 범위·시간과 할당량](verification/2026-12-01/windows-api-forms-and-clawrouter-native.json)

통합 커밋 `efddf808`에서 CI 12개 중 8개가 통과했다. macOS Intel은 이전에 시간 초과됐던 전체 명령과 네이티브 CLI 검사를 모두 마쳤다. 두 Windows 패키지의 검사용 설정 화면과 x64의 계정 저장소 시작 시간 초과, 호스팅 ARM64의 실제 트레이 검사는 실패했다. ARM64에서 ClawRouter 12개 공급자의 반복 조회 중앙값은 5.343→0.237ms, 관리 힙 할당은 857,344→39,288바이트였다. [작업별 판정과 후속 수정](verification/2026-12-01/efddf808-hosted-jobs.json)

Windows ClawRouter의 일반 원장(공급자 12개)을 Apple Silicon의 .NET에서 조회한 중앙값은 첫 요청 323.95→14.97ms, 반복 요청 2.013→0.057ms였다. 반복 요청의 관리 힙 할당은 856,056→39,328바이트였다. 246가지 입력 중 공개판의 메모리 상태에 영향을 받지 않는 234개는 이전·현재 Rust 라이브러리 모두 요청과 결과가 일치했다. 나머지 12개에서는 공개판이 유효한 큰 응답에도 간헐적으로 오류를 표시했다. [측정 조건·변동 사례와 이전 라이브러리 검증](verification/2026-12-01/windows-clawrouter-ledger-local.json)

`05915987`의 CI는 12개 작업 중 10개가 통과했다. Windows ARM64 트레이 등록은 공개판·후보·독립 테스트 창이 모두 실패했다. Intel Mac의 핵심 검사는 34분 40초에 통과했으나 다음 비교 빌드 도중 35분 제한에 도달했다. 후속 CI의 Intel 작업 제한을 50분으로 조정했다. [작업별 결과와 실패 단계](verification/2026-12-01/05915987-hosted-jobs.json)

Mac 공급자 설정은 저장 순서에서 처음 등장한 등록 ID를 먼저 표시하고, 나머지는 등록 순서를 유지한다. Apple Silicon과 Rosetta에서 각각 복원 설정 175개, 12,250행을 공개판과 대조했다. 창을 연 채 계정을 바꾸고 공급자를 추가한 결과와 4개 상태의 PNG가 일치했다. 화면을 한 번 그릴 때 일반 공급자 68개의 사용량·계정 요약 조회는 각각 136회에서 68회로 줄었다. 폐기된 ID 4,097개를 복원했을 때 표시 시간 중앙값은 18.89→15.44ms였고, 일반 목록에서는 측정값이 겹쳤다. [동작·화면·표시 시간과 ABI 검증](verification/2026-12-01/macos-provider-settings-order.json)

Mac의 ClawRouter·sub2api·Deepgram은 공개판 설정에 따로 저장된 주소 또는 프로젝트 ID를 우선한다. 48개 구성 중 14개에서 달랐던 요청 또는 설정값이 수정 후 모두 공개판과 일치했다. 따옴표로 감싼 기본 키는 공개판의 규칙으로 먼저 해석하며, 해당 키를 비워도 이름을 지정해 저장한 다른 키가 남는다. 각 아키텍처에서 222개 설정 중 51개 요청을 공개판 동작으로 복구했다. 공개판이 읽지 않는 CodeRim 보조 키가 있는 24개에서는 요청 차이가 남았다. [로컬 요청·설정 화면·Keychain 재개방 비교](verification/2026-12-01/macos-owned-provider-settings.json)

Mac의 OpenRouter 설정에서는 요청 제목과 리퍼러를 바꿔도 같은 계정의 사용량을 유지한다. 격리된 Keychain의 33개 저장 사례와 버전별 조회 35개를 Apple Silicon과 Rosetta에서 실행했다. 공개판과 후보의 요청은 34개 사례에서 같았다. 나머지 한 사례는 CodeRim 자체 저장소의 예전 키를 사용하는 프로필로, 이전 마이그레이션 후보부터 지원한다. 연결 전후의 SwiftUI 패널을 접고 펼친 네 화면은 각각 1,404,000픽셀이 일치했다. [요청·Keychain·화면 비교](verification/2026-12-01/macos-openrouter-settings.json) · [공개판 설정](verification/2026-12-01/macos-openrouter-settings/standard-fields-public.png) · [후보 설정](verification/2026-12-01/macos-openrouter-settings/standard-fields-candidate.png)

Windows 공식 스크립트 공급자 12개의 연결 화면은 공개판과 같은 순서로 환경 변수 이름·입력 컨트롤·저장 버튼을 표시한다. 합성 설정 504개씩 세 버전에서 실행했고, 공개판과 후보를 번갈아 열어 31개 필드의 저장·삭제를 186단계에서 확인했다. 최종 구현은 Gemini 화면을 열 때 스크립트 목록을 초기화하지 않았고, 측정한 네 경우 모두 폼 생성 할당량이 변경 전과 같았다. [비교 대상, 할당량과 플랫폼 범위](verification/2026-12-01/windows-script-connection-layout-local.json)

## First integrated candidate

The reference is the released v2.1.41 implementation. The first migrated slice at `ff1c5ed` links Rust accounting into a Swift or .NET desktop application when enabled. Its user interfaces, updater, provider account storage and CLI still use their existing implementations. The measurements below describe this revision. Recheck changed paths before using them for a release decision.

| Environment | Observed result at this revision |
|---|---|
| Apple M5, macOS 26.6.2 | Rebuilt both Universal apps. Verified arm64 and Intel Mach-O slices, Rust symbols in each candidate slice, macOS 14 minimum, and deep ad-hoc signatures. Both CLI executables passed 116 process checks for 70 provider IDs using fixture snapshots. |
| GitHub macOS arm64 | The Swift package reported 1,388 cases, 23 skips and zero failures. Explicit generated fetch and provider-add suites ran 1,357 and 477 cases with zero failures. The packaged-test CLI passed 116 checks. The separate host differential driver failed Swift actor isolation on this runner and on Intel. `deaeee4` fixes the driver. Local comparison with that change matched 81 normalization records and 60 parser records. |
| Windows Server 2025 x64 runner | Managed usage tests 34/34, Rust-enabled usage tests 38/38 and product tests 4,620/4,620. The pre-parsed normalization benchmark measured 40.67 ms managed and 61.02 ms Rust for 524,288 observations, with matching checksums and zero managed allocation. |
| Windows 11 ARM64 runner | Managed usage tests 34/34, Rust-enabled usage tests 38/38. The product suite had one failure out of 4,620. The first runner retained the summary only. |
| Linux CI | The Rust workspace passed rustfmt, Clippy with warnings denied, and release tests. |

[CI jobs for the first candidate](https://github.com/dlfkdLR/CodeRim/actions/runs/45729296152) · [Windows x64 samples](verification/2026-11-26/windows-x64-initial.json)

### Actual macOS windows

The original and candidate ran in separate empty disposable profiles with the same locale, preferences and screen scale. The fixture disabled real account and network access. Six paired comparisons each covered a 650 × 840 pixel window. The number of changed RGBA pixels and maximum error per channel were zero in all six. Folded and expanded states differed from each other at 32,517 pixels. The release and candidate still use the same native notch views. Populated dashboards, themes, settings, input events and animation are outside this comparison.

| Empty notch | Rebuilt v2.1.41 | Rust accounting candidate |
|---|---|---|
| Folded | [Reference PNG](verification/2026-11-26/folded-1-legacy.png) | [Candidate PNG](verification/2026-11-26/folded-1-candidate.png) |
| Expanded | [Reference PNG](verification/2026-11-26/expanded-1-legacy.png) | [Candidate PNG](verification/2026-11-26/expanded-1-candidate.png) |

Three launches per state gave median RSS at 4.25 seconds of 94,160 → 90,400 KiB folded and 94,400 → 89,232 KiB expanded. Median time until the observer first saw the window was 0.507 → 0.356 s folded and 0.296 → 0.384 s expanded. CPU over a three-second sample was 0.67% → 1.00% folded and 1.00% → 0.67% expanded. File caches, other processes and power state were uncontrolled. Cold start, steady idle CPU and energy remain unmeasured. The unstripped Universal GUI executable grew from 109,469,552 to 110,653,888 bytes. [RGBA comparisons](verification/2026-11-26/rgba-comparison.json) · [Binary hashes and sizes](verification/2026-11-26/artifacts.json)

### Apple accounting timings

Optimized arm64 builds used the same in-memory synthetic rows. Times are medians in nanoseconds per row. The last column is the median of eight paired wall-time ratios. Each corresponding process produced the same checksum and counts. All 20 source, fixture and driver hashes recorded in the original measurement match `ff1c5ed`. The report's Git head records the checkout before staging the host implementation.

| Workload | Swift ns | Rust candidate ns | Rust / Swift |
|---|---:|---:|---:|
| Typical token row and normalization | 7,771 | 1,120 | 0.145 |
| Token with rate limits, without ordinal | 9,520 | 1,440 | 0.150 |
| Mixed JSONL events | 6,132 | 3,408 | 0.556 |
| Non-token rows | 2,740 | 3,047 | 1.114 |
| Token row with an unsupported property | 7,971 | 8,302 | 1.047 |
| Typical pre-parsed normalization | 33.97 | 40.08 | 1.187 |

These workloads omit file scanning, SQLite commits, remote services and drawing. [Full 128 samples and input hashes](verification/2026-11-26/apple-accounting.json)

### Windows standalone Claude hooks and CodeRim accounts

The public Windows CLI commands `claude-session-start` and `claude-status` run in the Rust executable. An empty CodeRim selection still allows the status line to display percentages. Publishing those percentages requires a bound session, the currently selected CodeRim account and a matching result from the recorded official CLI's `auth status` command. Settings retains the encrypted account list and selected account in the Windows vault. The hook compares their encrypted versions and the public account identity. An earlier selection generation cannot populate a newly selected account. The WPF dashboard reads the resulting account-scoped snapshot. [Architecture and measurements](verification/2026-11-30/windows-owned-hook-selection.json)

Run `46364810666` exercised 29 states per architecture with native Windows x64 and ARM64 Rust processes, WPF selection, DPAPI and an isolated test executable that returned official-status fixtures. Both dashboards displayed the bound quota. Both hosts retained the previous snapshot when a held file handle prevented replacement, then published the next callback after release. The succeeding `4c7c2495` product revision also verifies the official login before reading session input. A separate Mac arm64 process test changed the official login while stdin remained open. A→B, B→A and B→B produced no registration or quota for selected account A, while A→A produced both. [Native job](https://github.com/dlfkdLR/CodeRim/actions/runs/46364810666) · [Per-architecture and independent records](verification/2026-11-30/windows-owned-hook-selection.json)

Independent Mac arm64 process comparisons covered 318 complete CLI invocations and 29 split inputs per implementation. Four selected invalid-surrogate cases now return the ordinary CLI error and exit code 1. Well-formed pairs and ignored fields preserve their public behavior. A separate alternating 12-process sample per command in an empty selection measured public-source .NET versus Rust medians of 30.08 → 2.35 ms for session start and 31.17 → 2.41 ms for status. These timings omit official CLI processes and Windows package installation. The formal harness recorded an inconclusive result for its unavailable automatic test selector. [Input digests, timings and independent scope](verification/2026-11-30/windows-owned-hook-selection.json)

The integrated `f1192b69` revision completed 31 selected-account operations on each Windows runner, including official A→B and B→A transitions during a live input stream. Each machine also installed the authenticated public v2.1.41 MSI, exercised failed and successful upgrades, confirmed the downgrade guard, restored the released MSI and removed it with the original profile intact. The installed standalone hooks passed 130 command comparisons and six fragmented inputs. Their running module lists contain no CLR or hostfxr. Across 12 alternating launches per binary, median session start and status times were 72.35 → 12.80 ms and 82.18 → 12.85 ms on x64, and 84.94 → 27.40 ms and 96.37 → 26.99 ms on ARM64. Total installed size changed from 210,192,960 to 206,640,801 bytes on x64 and 213,780,552 to 210,100,909 bytes on ARM64. [Both MSI jobs](https://github.com/dlfkdLR/CodeRim/actions/runs/46368466310) · [Signed release hashes, installed file and process receipts](verification/2026-11-30/windows-owned-hook-selection.json)

The official Claude hook keeps a usable percentage when a reset value is malformed. A 360,000-character Korean reset string previously grew the fixture to 1,080,199 bytes, beyond the dashboard’s 1 MiB read limit. The final reader and writer matched v2.1.41 across 21 captures, 12 existing snapshots and 12 separately clocked captures spanning local midnight, leap years and the year boundary. Dates without a day or year use the capture date. Both Windows architectures exercised 41 real CLI and WPF/DPAPI cases with an isolated official-status fixture in run `46373780205`. [Native and independent records](verification/2026-11-30/windows-hook-reset-dates.json) · [Windows run](https://github.com/dlfkdLR/CodeRim/actions/runs/46373780205)

The installed CLI on both Windows architectures preserved v2.1.41 output for local dates, minutes, seconds and 16-digit fractions. Across seven fresh processes per variant, the median offset-free timestamp took 226.67 → 11.38 ms on x64 and 195.86 → 16.45 ms on ARM64. The typed negative-zero offset took 212.94 → 228.32 ms and 193.42 → 222.15 ms respectively. A separate macOS arm64 comparison matched all 279 packaged command results in nine time zones, including the day before Samoa’s 2011 date-line move. After fixing the test enumerator’s import library, run `46381769434` matched all 5,500 regional offsets on each Windows architecture, including 56 ambiguous and 48 invalid local times per host. [Native MSI and local date evidence](verification/2026-11-30/windows-cli-local-dates.json) · [Windows run](https://github.com/dlfkdLR/CodeRim/actions/runs/46377098139)

The standalone Windows CLI reads sparse quota windows, optional fields and ordinary nested extensions. In run `46381769434`, both architectures matched 86 CLI outputs with the managed sibling removed and another 98 with the full layout. For nested extensions, seven fresh processes per binary measured 138.47 → 10.36 ms on x64 and 211.86 → 25.68 ms on ARM64. Sparse records took 122.58 → 10.05 ms and 190.31 → 25.06 ms respectively. The installed public and candidate MSI phases separately matched all 14 inputs. In those phases, sparse records took 163.15 → 10.37 ms on x64 and 183.42 → 14.10 ms on ARM64. On macOS, all 762 independently constructed packaged CLI invocations matched the v2.1.41 source executable, including malformed cached readings and private labels omitted from output. [Windows and Mac measurements](verification/2026-11-30/windows-cli-sparse-records.json)

The installed Windows CLI at `aed82555` matched the public v2.1.41 MSI on all 19 CLI inputs per architecture, including explicit ISO offsets, fractional seconds and local dates at the supported calendar boundaries. Both package jobs passed 15 candidate lifecycle checks and six public upgrade and rollback phases. Seven fresh processes per input gave x64 public/candidate medians of 164.37/9.39 ms for negative zero, 164.73/9.34 ms for a short offset and 164.73/9.41 ms for a fractional offset. ARM64 medians were 200.65/15.09, 198.25/15.22 and 198.38/15.72 ms. The local calendar floor uses the typed host on these Windows machines and measured 159.32/165.58 ms on x64 and 196.60/207.22 ms on ARM64. A separate source comparison checked both sides of the released date grammar on 10,472 strings. The independent local comparison matched 224 CLI outputs, 70 calendar renderings and 14 CodeRim-owned hook captures. The formal packet remained inconclusive. [Measurements and scope](verification/2026-11-30/windows-cli-explicit-dates.json) · [Windows workflow](https://github.com/dlfkdLR/CodeRim/actions/runs/46384396475)

The Windows official connector catalog at `3ee6c664` uses settings derived from the exact bundled scripts. Twelve concurrent readers in an independent test obtained the same 30 ordered fields for 11 official connectors. A reformatted checkout with Windows line endings retained the fast path, and a changed xAI source uses the existing evaluator to read its current fields. In seven paired, fresh macOS .NET processes the OpenRouter-only lookup measured 775.11 ms and 11,652,112 allocated bytes for v2.1.41 and 37.51 ms and 356,456 bytes for the candidate. Reading all official connectors measured 768.70/37.13 ms and 11,653,456/923,280 bytes. The success mapper at `a48fa605` reuses the selected definition. Twenty-one fresh-process pairs with the real OpenRouter script and a local HTTP handler measured 894.92/894.33 ms in the successful read. Total process CPU was 941.56/949.34 ms. The time distributions overlapped, and the candidate allocated approximately 3 MB less. Independent synthetic/Venice replies and direct legacy mapping matched the release. The managed WPF project cross-compiled; its installed controls and both native Windows architectures have dedicated CI checks. The formal packet remained inconclusive. [Scope and measurements](verification/2026-11-30/windows-owned-script-settings.json)

On Windows at `4e25a2d9`, the first OpenRouter settings lookup took 213.40/35.77 ms on x64 and 305.49/49.27 ms on ARM64 for v2.1.41 and the candidate. All 11 official providers took 211.89/35.44 ms and 307.86/49.94 ms. The first successful OpenRouter request took 364.27/357.19 ms on x64 and 513.74/511.67 ms on ARM64, with allocation falling from 5.87–5.89 MB to 2.89–2.90 MB. The installed WPF smoke encountered its disabled OpenRouter fixture on both platforms. The navigation fixture correction is `81453b6b`. [Native Windows measurements and package scope](verification/2026-11-30/windows-owned-script-settings-native.json)

The official Windows Venice API-key reader at `96cd0699` projects billing balances using Rust. Changes to the bundled provider or prelude use their actual scripts. Uncommon JSON or amount representations can reuse the received response in the existing evaluator. In 325 independent mocked transport cases, the release, previous revision and candidate sent the same requests, read the same inputs and propagated interruption. The candidate corrected the initial positional-array projection. Two 2,097,151-byte responses returned a balance or authentication request where the released VM exhausted its allocation limit. Repeated fresh-process checks verified this difference and preserved rejection above 2 MiB. A separate 91-case comparison of the final source used seven fresh process pairs on macOS. First-read medians were 660.27/28.24 ms and 12,403,392/387,736 allocated bytes for release/candidate. Repeated reads measured 2.705/0.065 ms and 586,144/22,744 bytes. [Mocked HTTP scope, numeric cases and measurements](verification/2026-11-30/windows-venice-balance.json)

The standalone Windows CLI handles up to 10,000 cost-history rows per visible or cached reading at `953e93f2`. The previous Rust dispatcher handed an otherwise valid 513-row history to the managed companion. Every row still passes validation even when the command or provider selection omits it from output. An independent test used 98 files and 228 commands across seven executable layouts, including invalid last rows, seven separate 10,000-row histories, and the 8 MiB input limit. On Apple Silicon, the 10,000-row usage JSON request took 156.15 ms with the previous dispatcher and 17.38 ms with the first native implementation. A separate 17-pair comparison of the first and final native implementations reduced the 10,000-row tokens request from 12.73 to 7.21 ms and peak RSS from 11.93 to 5.49 MB. The CLI passed 122 native-only and 115 complete-package comparisons locally. [Source replay, scope and measurements](verification/2026-11-30/windows-full-cost-history.json)

## Integrated desktop results

The migration build combines the Rust macOS companion CLI, Apple model cost estimation and notch path generation with shared accounting. The Windows desktop uses Rust for normalization and period aggregation. Stock native builds remain available for comparison. Product source in the counted directories changed from 88,673 lines at v2.1.41 to 92,397 at `df7091d`. Rust accounts for 3,021 lines (3.27%). These counts include retained implementations, comments and inline Rust tests. [Counts and scope](verification/2026-11-26/production-source-lines.json)

| Check | Actual outcome |
|---|---|
| macOS CLI | The integrated Universal candidate at `df7091d` matched stdout, stderr and exit status across 246 paired Swift/Rust invocations and passed 116 standalone checks covering 70 providers. The native arm64 and Intel CI jobs passed. Local Intel-slice comparisons used Rosetta. |
| Apple JSONL and pricing | The expanded parser at `670e8e5` matched 1,104 reference outputs. At `df7091d` the compiled host contract matched 102 normalization and 96 parser rows. The pricing driver compared 774 estimates, including missing models, incomplete data, custom rates and the four exact Foundation Decimal components on arm64 and Intel. [Parser oracle](verification/2026-11-26/apple-jsonl-records.json) |
| Real macOS window | The publicly distributed v2.1.41 app and the Universal candidate at `0a8c675` used the same screen and separate disposable profiles. All six folded/expanded pairs matched every RGBA pixel. Switching state changed 32,517 pixels. The separate path oracle matched 720 paths, 12,096 coordinates and 48 rendered images. [Window comparison](verification/2026-11-26/v2141-to-0a8c675-empty-windows.json) · [Path and image comparison](verification/2026-11-26/notch-shape.json) |
| Populated Apple views | Thirteen static states matched every pixel. These included light and dark menus, account settings and provider cards. A running-session card differed only within its 17 × 17 pixel activity indicator, whose animation also changes between identical-binary captures. [Fixtures and independent repeats](UI_COMPARISON.md) |
| Windows installation | At `3e923aa` the x64 Windows Server 2025 and Windows 11 ARM64 runners passed all 4,620 product tests each. Both package jobs verified their ZIP, 14 MSI lifecycle checks and six MSIX checks, including native GUI activation, both aliases and uninstall. Real Windows 11 x64 desktop coverage remains open. [Receipts](verification/2026-11-26/windows-install-3e923aa.json) |
| Integration CI | The `095ec6b` run passed. The later `3e923aa` run failed in one macOS test (two assertions), after a live hover timer could fold a notch while the test waited for an edge transition. `ca03287` keeps a real panel, separates cursor input, and observes the actual fold/reopen sequence. The four affected tests passed locally. All nine jobs then passed at `df7091d`, including the macOS product and stress tests. [Subsequent passing run](https://github.com/dlfkdLR/CodeRim/actions/runs/45734164394). [Earlier passing run](https://github.com/dlfkdLR/CodeRim/actions/runs/45730445252) · [Failure](https://github.com/dlfkdLR/CodeRim/actions/runs/45732393905) · [Integrated run](https://github.com/dlfkdLR/CodeRim/actions/runs/45734164394) |
| macOS install and restore | The rebuilt legacy ZIP and DMG measured 32,952,955 and 38,431,334 bytes. With external dSYM files and the Rust CLI, local `3e923aa` packages measured 25,649,585 and 29,026,185 bytes. Both installed copies passed signature, checksum, architecture and CLI checks. Candidate signatures were ad hoc. Symbol separation accounts for much of the size change. [Installation receipt](verification/2026-11-26/rust-cli-installation.json) |
| Dependencies | The recorded OSV query returned zero matching published advisories for all 16 registry package versions in this exact lockfile on 2026-11-26. [Lockfile hash and per-version result](verification/2026-11-26/cargo-advisories.json) |

### Paired measurements

| Workload | Reference | Rust candidate | Conditions |
|---|---:|---:|---|
| Windows x64 normalization | 59.63 ms | 22.02 ms | 524,288 in-memory observations, matched output, seven pairs at `3e923aa`. [Samples](verification/2026-11-26/windows-x64-3e923aa.json) |
| Windows ARM64 normalization | 27.27 ms | 10.84 ms | Same workload, different hardware from x64. [Samples](verification/2026-11-26/windows-arm64-3e923aa.json) |
| Windows period aggregation | x64 13.81 ms, ARM64 11.14 ms | x64 10.10 ms, ARM64 8.17 ms | Native runners at `df7091d`. Each process aggregated 8,192 retained events 64 times. [x64](verification/2026-11-26/windows-x64-df7091d-periods.json) · [ARM64](verification/2026-11-26/windows-arm64-df7091d-periods.json) |
| macOS CLI usage text, wall | 17.65 ms | 14.28 ms | 13 pairs, native arm64, 70 synthetic providers. Process CPU went from 14.31 to 11.21 ms and peak RSS from 10.39 to 9.58 MiB. The `--version` wall median increased from 11.15 to 11.47 ms. These measurements predate the final numeric-boundary fixes. [Raw samples](verification/2026-11-26/cli-timings.json) |
| macOS pricing, CPU per sample | 26.58 µs | 22.61 µs | Nine alternating process pairs with 6,144 samples per process. Wall time fell from 26.82 to 22.99 µs. Median peak RSS rose by 128 KiB. [Measurements](verification/2026-11-26/model-cost-timings.json) |

### Stored history and process resource measurements

The Mac SQLite candidate at `3e43204` reads current period totals in one pass inside the existing transaction. The original checks retain responsibility for negative or possibly overflowing historical rows. The differential driver exercised 109 initial cases and a separate review exercised 263 comparisons including noncanonical SQLite storage, NULL write counts, invalid dates, statement errors and transaction cleanup. Seven alternating samples of four reads each used 32,768 synthetic rows. The recent workload measured 17.79 → 4.99 ms and the mixed workload 11.36 → 5.42 ms. The all-old workload used the original sum after an index probe and measured 4.36 → 4.41 ms. These times measure uncached period scans. [Raw timings](verification/2026-11-26/macos-sqlite-periods.json)

Windows period aggregation on `df7091d` processed 524,288 retained events in 13.81 → 10.10 ms on x64 and 11.14 → 8.17 ms on ARM64. Each of seven paired samples produced equivalent checksums. [x64 samples](verification/2026-11-26/windows-x64-df7091d-periods.json) · [ARM64 samples](verification/2026-11-26/windows-arm64-df7091d-periods.json)

A first empty-profile desktop measurement covered the published app and `df7091d` on an Apple M5 plugged into AC power. Each of three interleaved pairs used a 15-second warm-up and a 65-second observation. The medians across runs were 1.33% → 2.13% CPU, 1.13 → 2.31 joules charged to the app PID, and 46.48 → 44.15 MB final resident memory. Two individual pairs favored the candidate on CPU and energy. Background build activity and memory pressure varied, and window visibility was not explicitly sampled. Battery runtime and steady-state power remain open. [Every sample](verification/2026-11-26/gui-idle-preliminary.json)

A repeat on the same M5 used a 45-second warm-up, a 120-second sample and three interleaved pairs. The observer verified one visible layer-25 window at both ends of all six samples. Median process CPU was 0.599% for the published v2.1.41 app and 0.777% for the `df7091d` candidate. Energy charged to the main process was 1.40 and 0.86 J, respectively. Final resident memory was 25.49 and 33.00 MB, while the memory footprints were 23.51 and 23.56 MB. All three pairs used more CPU in the candidate. Builds and other system activity shared the machine. This is an unresolved idle CPU result for this candidate, and a process counter on AC power cannot establish battery runtime. [Samples](verification/2026-11-26/gui-idle-settled-df7091d.json) · [Benchmark](../../Scripts/rust_migration/benchmark_gui_idle.py)

### Windows parser and profile recovery

The nine jobs at `bc58c0b` passed, including native macOS Intel and arm64, native Windows x64 Server 2025 and Windows 11 ARM64, both Windows installers and the macOS product and package runs. The Windows test processes used a real SQLite profile seeded by the v2.1.41 scanner. Across eight launches the candidate read 173 tokens, appended to 213, and the old scanner reopened that profile and appended to 222. Restoring the pre-upgrade backup returned 173. Both architectures retained all seven populated tables at schema 2. [CI](https://github.com/dlfkdLR/CodeRim/actions/runs/45736150901) · [x64 profile](verification/2026-11-26/bc58c0b-windows-x64-data-rollback.json) · [ARM64 profile](verification/2026-11-26/bc58c0b-windows-arm64-data-rollback.json)

| Native Windows parse workload | Managed median | Rust candidate median |
|---|---:|---:|
| x64 token records | 137.33 ms | 37.12 ms ([samples](verification/2026-11-26/bc58c0b-windows-x64-parse-tokens.json)) |
| x64 mixed input | 258.41 ms | 191.62 ms ([samples](verification/2026-11-26/bc58c0b-windows-x64-parse-mixed.json)) |
| ARM64 token records | 122.03 ms | 29.87 ms ([samples](verification/2026-11-26/bc58c0b-windows-arm64-parse-tokens.json)) |
| ARM64 mixed input | 239.66 ms | 168.87 ms ([samples](verification/2026-11-26/bc58c0b-windows-arm64-parse-mixed.json)) |

### Apple interface and phone integration

Across 204 chart presentations on each architecture the decoded points, stack positions, legend and selection outputs were identical. The arm64 notch sizing comparison matched all 12,000 values, including wrapped status text and boundaries one floating-point step apart. The median session-fit operation took 60.02 ns in Swift and 23.84 ns in the Rust candidate across nine pairs of 250,000 operations. [Chart process samples](verification/2026-11-26/analytics-chart.json) · [Session-fit samples](verification/2026-11-26/notch-card-fit.json)

The retained v2.1.41 desktop snapshot passed through the local SQLite relay and the iPhone decoder. The local relay passed 101 tests. An iPhone 17 Pro simulator on iOS 26.5 passed 41 unit/lifecycle cases and two dashboard UI tests. The separate mobile policy comparison exercised 920 provider selections and 5,000 Live Activity version comparisons, with identical outputs for the stable Swift, current Swift and Rust paths. [Mobile build and test details](MOBILE.md)

The opt-in relay quick picker matched 4,800 independently compared states, moves, selections and errors on the released JS, current JS and Wasm paths. The workerd test exercised the Worker and its SQLite Durable Object locally. The final 3,984-byte Wasm file had the same hash in two checkout locations. At 100 providers, prepared desktop-state processing took a median of 338.04 ms for the released JS, 3.90 ms for a linear JS implementation and 3.79 ms for Wasm. Removing repeated searches accounts for most of the difference. [Samples](verification/2026-11-26/relay-quick-picker.json)

The WidgetKit extension now evaluates only the selected provider across its 16 timeline dates. A small Rust archive shares freshness and reset rules with the CLI. Both architectures of the Universal extension contain the widget function and link without SQLite. The v2.1.41 source, a Swift implementation that evaluates only the selected provider, and the Rust variant matched on 17,280 date/provider readings and 576 complete wire objects per architecture. Local x86_64 execution used Rosetta. In a 70-provider fixture, a freshly updated timeline took 2,055.29, 27.00, and 27.44 µs, respectively. Selecting the provider once accounts for most of the gain. The timing excludes WidgetKit scheduling and actual display. [Nine workloads](verification/2026-11-26/widget-timeline.json)

Windows GitHub device authorization uses Rust for polling and expiry decisions. The reference and both candidates produced identical request, prompt, timing, save and result traces across 1,144 simulated sign-ins. Independent verification used a network-denied process. A live sign-in with a provider-issued token is still open. [Scope, ABI and checks](GITHUB_DEVICE.md)

The Apple collector now retains the scanned partial prefix and obtains LF offsets in batches of 128. The native and Rust delimiter drivers matched 325 cases on both slices, including nonzero Data indices, consecutive newlines, continuation chunks and unused trailing bytes. For 256 KiB of 512-byte records the arm64 median delimiter-only time was 496.70 µs in the original loop and 7.40 µs with Rust. This excludes JSON parsing, fingerprinting and commits. [Five workloads](verification/2026-11-26/macos-line-boundaries.json)

The separate inbound relay experiment preserved the stable snapshot sanitizer output in 2,400 independently checked cases. Its Wasm path took 0.934 to 1.067 times the original runtime across six workloads. Transferring numeric values from the parsed JavaScript object and reconstructing the public JSON dominated the cost. The integrated candidate retains the released sanitizer. [Measurements against v2.1.41](verification/2026-11-26/relay-snapshot-experiment.json)

## Data recovery

The migration branch also corrects pre-existing overcounting from damaged Apple SQLite checkpoints. A focused Apple run covered the collector, database and normalizer with 68 passing cases. The new unchanged-source assertion first failed against the implementation that could report exact quality while a negative counter was stored. Its fix is in `3a83589`. The regression keeps 100 historic tokens, anchors at 120 without charging the missing interval, then records 7 at 127 and keeps 107 after reopening. [Recovery behavior and limits](ACCOUNTING.md#restoring-a-damaged-apple-sqlite-checkpoint)

The database was also exercised by the signed, notarized **published** v2.1.41 app, the Rust candidate and the same published app in succession. A synthetic Codex log produced 100, then 25, then 8 additional tokens. All historical event identities and the profile fingerprint key survived. Restoring the pre-upgrade SQLite backup and reopening the published app reproduced all three event identities and the final byte offset. SQLite integrity remained `ok` at schema 18 throughout. The test uses one disposable profile and covers locally stored usage. [Machine result](verification/2026-11-26/v2141-to-0a8c675-sqlite.json) · [Reproduction script](../../Scripts/rust_migration/check_macos_data_rollback.py)

## Mac launch and idle measurements

On an M5 Mac the v2.1.41 ad-hoc rebuild and the similarly signed `6661448` Universal candidate each opened a folded notch in 14 launches. Across seven alternating pairs, median time from spawning the process to observing its layer-25 window was 307.28 → 289.67 ms with a fresh disposable profile and 307.67 → 278.60 ms on reopening that profile. The OS file cache was uncontrolled. This covers first use and profile reuse. [Process samples and binary hashes](verification/2026-11-26/gui-launch-6661448.json)

After the folded and idle presentation timers were changed, a separate three-pair run compared `67879c6` to the published v2.1.41 app. A 45-second settling period preceded each 120-second observation. Median CPU was 1.481% → 1.550%, resident memory 24.20 → 26.71 MB, footprint 23.64 → 23.72 MB, and the process energy counter 3.646 → 3.555 J. Repeating with both binaries ad-hoc signed gave 0.705% → 0.843% CPU, 31.11 → 31.65 MB resident memory, 23.53 → 23.54 MB footprint and 0.847 → 0.853 J. Both runs used AC power and concurrent machine activity varied. Idle CPU, resident memory and battery runtime remain open release gates. [Published build comparison](verification/2026-11-26/gui-idle-67879c6.json) · [Matched-signature comparison](verification/2026-11-26/gui-idle-matched-signatures-67879c6.json)

## Desktop data and analytics

The v2 stored event identifiers matched the original implementation for 2,614 cases on arm64 and x86_64. The collector continues to authenticate bytes with the OS HMAC implementation. The native benchmark for a sequence of 8,192 records gave 21.395 → 3.134 µs per record. [Samples](verification/2026-11-26/usage-identity-timing.json)

The Mac settings activity charts matched the released scanner in 196 scenarios and 2,400 additional distribution cases on each architecture, including duplicate reporting days and ties between names. On hosted Windows, the model-series monthly chart took 62.50 → 16.91 µs on x64 and 71.45 → 18.60 µs on ARM64. The token-type chart uses the existing managed path. Windows session grouping separately matched 119 contract checks and 96 independently traversed synthetic graphs. [Mac activity samples](verification/2026-11-26/activity-distribution-final.json) · [Windows x64 charts](verification/2026-11-26/404018c-x64-settings-chart.json) · [Windows ARM64 charts](verification/2026-11-26/404018c-arm64-settings-chart.json) · [Session grouping samples](verification/2026-11-26/windows-session-totals-final-performance.json)

At `6661448` the counted sources contain 4,644 Rust lines among 95,343 total (4.871%). This source count includes the retained native and fallback implementations. Feature coverage is tracked separately in the inventory. [Language counts](verification/2026-11-26/production-source-lines.json)

## Release status

The migration branch is experimental. The data-collection and account flows, all UI surfaces, credentials and settings, mobile/relay compatibility, product-wide performance, long-running stability, upgrades, rollback and distribution signatures require further implementation or evidence. The published v2.1.41 artifacts remain the recovery reference. [Inventory](BASELINE.md) · [Build and rollback details](ARCHITECTURE.md)

## 데스크톱 데이터와 배포 경로 추가 검증

`61e8b95`에서 같은 기준으로 센 제품 소스는 98,112줄이며 Rust는 6,601줄(6.728%)이다. 공개 v2.1.41은 88,673줄이다. 두 구현을 대조하는 기간에는 기존 네이티브 코드와 호환 경로도 소스에 포함된다. [언어별 집계](verification/2026-11-26/production-source-lines.json)

| 사용자가 거치는 경로 | 대조한 결과 | 범위와 근거 |
|---|---|---|
| macOS 설정의 기간별·모델별 통계 | CPU 두 종류에서 각각 실제 DB 96가지의 전체 결과 또는 오류가 같았다. 65,000행을 조회한 9쌍의 중앙값은 공개 소스 162.34ms, 같은 브랜치의 Swift 161.73ms, Rust 경로 122.52ms였다. | 기존 SQLite 읽기 트랜잭션을 공유한다. 행 합계의 범위를 넘거나 지원하지 않는 모델 키는 기존 SQL에서 처리한다. [크기별 측정](verification/2026-11-26/macos-analytics-full-scan.json) · [같은 조건의 세 구현](verification/2026-11-26/macos-analytics-control.json) |
| macOS 세션과 활동 상태 | 정방향 읽기는 8MiB, 128바이트 간격에서 19.71→4.56ms였다. 역방향 활동 조회는 arm64와 Rosetta에서 각각 1,144개 관측값이 일치했다. 뒤에 8MiB가 쌓인 2KiB 간격 로그는 21.28→1.97ms였다. 작은 64바이트 꼬리는 0.182→0.191ms였다. | 마지막 줄의 미완성 상태, 파일 교체, 추가 쓰기, 잘린 파일, 읽기 한도와 타임스탬프를 포함한다. 실사용 채팅 파일 접근 없이 임시 파일의 실제 디스크립터로 실행했다. [정방향](verification/2026-11-26/macos-transcript-read.json) · [역방향](verification/2026-11-26/macos-turn-boundaries.json) |
| macOS 노치 위치와 알림 | 화면 가장자리·패널·컨트롤의 좌표 2,020개가 각 CPU에서 같았다. 알림 정책은 4,731개 상태를 대조했다. | AppKit이 실제 패널과 마우스 이벤트를 소유한다. 좌표 계산 단독과 창 이동을 포함한 시간은 각각 기록했다. [노치 배치](verification/2026-11-26/macos-notch-panel-placement.json) · [알림 정책](verification/2026-11-26/macos-quota-alerts.json) |
| macOS 명시적 Ollama 키 | 별도의 Security 키체인에서 저장·교체·공백·취소·잠금·삭제 후 다음 프로세스가 본 결과를 확인했다. 여덟 단계에서 같은 키체인의 다른 항목도 유지됐다. | 테스트 전용 키체인에서 합성 키만 사용했다. [저장소 결과](verification/2026-11-26/macos-ollama-keychain.json) · [실제 설정 UI](MAC_OLLAMA_KEY.md) |
| macOS 업데이트와 재시작 | 공개 v2.1.41 앱·ZIP·피드 서명, 각 1비트 변조 거부, 공식 Sparkle 2.9.6의 QA 피드 7건을 확인했다. 종료를 보류한 임시 앱은 원본 64.78초, 후보 60.18초에 LaunchServices의 다시 열기 이벤트를 받았다. 정상 종료와 롤백된 번들에서는 해당 앱이 다시 실행됐다. | Rust는 기존에 서명하는 CLI 실행 파일을 번들 내부 별칭으로 호출한다. Sparkle 자체가 설치하는 새 서명 버전과 공개 채널 업그레이드는 최종 게이트로 남는다. [Sparkle 검사](verification/2026-11-26/macos-sparkle-stable.json) · [실제 앱 이벤트](verification/2026-11-26/macos-update-reopen.json) |
| Windows 사용 기록과 CLI | x64·ARM64에서 각 33개 실제 SQLite 프로필의 복원 결과 및 69개 CLI 사례의 출력·오류·종료 상태를 비교했다. 4만 행 복원 중앙값은 x64 81.75→68.81ms, ARM64 128.54→93.15ms였다. 관리 코드로 같은 커서를 사용하면 각각 66.31ms, 93.27ms였다. | SQLite 커서를 바꾼 효과가 측정치에 포함된다. CLI의 UTF-16 입력 속도는 이 실행 이후에도 별도로 추적한다. [기록 복원](verification/2026-11-26/windows-retained-history-native.json) · [CLI](verification/2026-11-26/windows-cli-native.json) · [설정 차트](verification/2026-11-26/windows-settings-chart-process.json) |
| Windows MSI 복구 | 배포한 v2.1.41 MSI를 각 CPU에 설치하고 업그레이드 중 실패를 주입했다. 원래 바이너리·등록 상태·PATH·바로가기·CLI 읽기를 확인한 뒤, 정상 업그레이드·다운그레이드 거부·제거·공개 원본 재설치를 검증했다. | 업그레이드 경로를 만들기 위해 QA MSI의 등록 버전만 2.1.42로 사용했다. [단계별 결과와 CI 아티팩트 해시](verification/2026-11-26/windows-stable-msi-replay.json) |
| iPhone 대시보드와 Live Activity | 원격 iPhone 17 Pro 시뮬레이터에서 46개 테스트가 통과했다. 초기 빈 화면, 기기 선택, 오프라인 할당량과 작업 제목을 다룬다. | 실기기 잠금화면에 표시되는 Live Activity는 추가 확인이 필요하다. [XCTest](verification/2026-11-26/ios-1095a7a-tests.json) · [12,000개 상태](verification/2026-11-26/ios-island-reading.json) |
| 모바일 릴레이 기기 상태 읽기 | 이미 가져온 기기 데이터에서 응답을 구성해 건당 SQL 조회가 8회에서 5회로 줄었다. 16개 기기·100개 서비스에서 연속 48회 요청의 중앙값은 108.90→57.42ms였고, 같은 방식으로 최적화한 JS는 57.59ms였다. | 로컬 SQLite에서 1,692개 경계 입력과 재개방을 검증했다. 배포된 릴레이 변경은 별도의 승인 조건에 속한다. [응답·저장 결과와 측정치](verification/2026-11-26/relay-snapshot-read.json) |

개별 기능의 비교 결과와 정식 승인 판정은 별도로 기록한다. 설정 통계의 development-harness 결과는 INCONCLUSIVE였다. 역방향 로그와 업데이트 재시작의 판정은 REJECT였다. 각각 Cargo.lock 및 CI 워크플로의 변경이 고정된 검증 입력에 걸렸다. 업데이트 패치의 CI 파일은 작업 허용 경로에서도 벗어났다. 공개 서명, GUI 동작, 프로세스 성능, 장시간 수집과 물리 기기 검증을 포함한 전체 병합 요건은 계속 적용된다.

macOS에서 통합 후보 `4325275`의 Universal 2 앱을 실제 ZIP·DMG로 만든 뒤 각각 새 디렉터리에 설치했다. 두 설치 모두 번들 서명, 앱·위젯·재시작용 CLI 해시와 CLI 116개 검사를 통과했다. ZIP은 25,827,360바이트, DMG는 29,230,449바이트였다. 기존 공개 ZIP은 33,022,789바이트이며 배포 서명·공증 조건이 다른 두 빌드의 크기다. [설치 결과와 체크섬](verification/2026-11-26/macos-restart-packages.json)

## 설정 창, 제공자 순서, iPhone과 재시작 실측

공개 v2.1.41과 Universal 후보 `4325275`의 실제 macOS 설정 창을 같은 Mac에서 열었다. General, Usage, Providers, Notch, Diagnostics, Information을 960×672pt와 860×620pt에서 각각 촬영했다. 어두운 데스크톱에서는 원본 앱 사본을 사용했고, 밝은 모드에서는 독립된 QA 사본의 Info.plist에 Aqua를 지정해 로컬 서명했다. 각 빌드의 Mach-O UUID가 두 모드에서 일치했다. 창 소유 PID와 제목을 확인한 뒤 촬영한 24쌍의 RGBA 픽셀 56,559,360개와 접근성 계층의 역할·문자열·순서가 모두 일치했다. 별도 ImageIO 디코더로 재촬영본까지 96장 전부를 대조했다. 이 자료에서 Usage의 7일 차트는 빈 상태다. 하네스의 네이티브 검증 어댑터와 비대화형 검토 서명이 없어 공식 판정은 INCONCLUSIVE였다. [24쌍 비교](verification/2026-11-26/macos-settings-window.json) · [독립 확인](verification/2026-11-26/macos-settings-window-independent.json)

| 실제 설정 창 | 공개 v2.1.41 | Rust 후보 |
| --- | --- | --- |
| 밝은 모드, Providers | [화면](verification/2026-11-26/settings-light-compact-providers-reference.png) | [화면](verification/2026-11-26/settings-light-compact-providers-candidate.png) |
| 어두운 모드, Notch | [화면](verification/2026-11-26/settings-dark-normal-notch-reference.png) | [화면](verification/2026-11-26/settings-dark-normal-notch-candidate.png) |

제공자 정렬은 저장된 순서, 사라진 계정, 중복 ID와 Unicode 등가 문자열을 포함한 2,425개 결과를 Apple Silicon과 Rosetta 각각에서 공개 소스와 대조했다. 등록 순서가 이미 같으면 배열을 재사용한다. 큰 목록에서 검색량이 누적된 경우 Rust가 같은 그룹 내 원래 등록 순서를 보존해 나머지를 정렬한다. M5 최적화 빌드의 7회 중앙값은 350개 역순에서 82.9→25.8μs, 항목 일부가 사라진 경우 78.8→26.8μs였다. 같은 자료구조의 Swift 대조군은 각각 26.7μs, 27.6μs였다. 70개 역순은 4.14μs로 양쪽이 비슷했다. [전체 입력별 측정](verification/2026-11-26/macos-provider-order-performance.json)

정규 ISO 8601 로그 시각을 읽는 두 진입점은 각 아키텍처에서 21,935개 입력의 결과를 날짜 비트 단위로 대조했다. 기존 Foundation 경로가 필요한 입력도 포함했다. 접힌 노치의 커서 처리 개선은 직전 후보와 3쌍의 28초 관찰에서 CPU 0.643%→0.217%였다. 공개판 대비 배터리 수명은 별도 측정 대상이다. [시간 파서 실측](verification/2026-11-26/macos-log-timestamp.json) · [유휴 CPU의 조건과 원자료](verification/2026-11-26/macos-notch-idle.json)

iPhone Live Activity 자동 시작·중지 조건은 각 아키텍처 13,056개 상태 전이, 대시보드 응답과 Island 업데이트 간 충돌 처리는 각각 4,352개 시나리오를 기존 동작과 대조했다. 장치용 Release 빌드와 시뮬레이터용 XCTest 빌드의 심볼도 확인했다. 이는 실기기 APNs 수신의 검증과 별개다. [자동 시작·중지](verification/2026-11-26/ios-follow.json) · [대시보드 갱신](verification/2026-11-26/ios-snapshot-refresh.json)

macOS 업데이트 재시작 실험에서 공개판의 AppKit 재열기 콜백이 CI의 시간 제한에 걸렸다. Finder처럼 LaunchServices에 등록된 accessory 앱을 같은 조건으로 실행하도록 QA 드라이버를 고쳤다. 로컬 수정본의 6개 시나리오를 실행했다. 종료가 거부된 앱을 다시 연 시간은 공개판 63.75초, Rust 60.07초였고, 빠른 종료와 기존 번들 복귀 경로도 원래 번들을 열었다. [LaunchServices 실험](verification/2026-11-26/macos-restart-launchservices.json)

## 한 시간 연속 수집

공개 v2.1.41과 후보 `6661448`을 같은 Mac에서 실행하고 각자의 임시 프로필에 60초 간격으로 합성 Codex 기록을 추가했다. 첫 시도는 36개 관측까지 일치한 뒤 후보가 종료 코드 0으로 끝났다. 원인은 확인되지 않았다. 두 번째 시도는 3,601.11초 동안 두 프로세스가 모두 유지됐다. 61개 관측 모두 각 이벤트의 토큰 수, 누적 워터마크, 파일 오프셋, 스키마 18과 SQLite 무결성을 확인했다. 마지막 누적량은 239토큰, 파일 오프셋은 17,534바이트였다. 이 시간 동안 각 앱의 노치 창은 관측마다 하나였다. [두 시도의 전 구간 관측과 리소스 수치](verification/2026-11-26/macos-collection-soak.json)

## 다운로드한 후보와 실제 실행 결과

전체 검사가 통과한 `7b13d53`의 macOS QA 설치 파일 두 개를 CI에서 다시 내려받아 Apple Silicon Mac의 임시 경로에 설치했다. 다운로드 묶음과 내부 파일의 SHA-256이 CI와 일치했다. ZIP은 26,469,519바이트, DMG는 29,876,573바이트였다. 각각 서명 무결성, Universal 본체·위젯·재시작 도우미, 위젯 심볼 및 CLI 116건을 확인했다. 테스트 파일은 ad hoc 서명이다. [다운로드·설치 기록](verification/2026-11-26/macos-downloaded-ci-packages.json) · [전체 CI](https://github.com/dlfkdLR/CodeRim/actions/runs/45752244999)

Windows x64와 ARM64의 네이티브 CLI에서 공개 구현과 각각 81쌍의 결과가 같았다. 호환 도우미를 제거하고 각각 38개 입력도 실행했다. UTF-16BE 파일의 콜드 실행 중앙값은 x64에서 168.67→12.03ms, ARM64에서 191.03→22.60ms였다. 도우미가 처리하는 확장 스키마 입력에서는 각각 174.17→185.51ms, 189.41→220.80ms로 늘었다. 이 경로와 WPF 앱은 여전히 .NET을 사용한다. [실행 파일 해시·워크로드별 7회 측정](verification/2026-11-26/windows-standalone-7b13d53.json)

macOS 기본 제공자 아이콘은 아키텍처마다 경로 156개와 SwiftUI 이미지 312개의 sRGB 픽셀 1,562,184개가 기존판과 일치했다. 48개 스레드에서 캐시가 교체된 뒤에도 보유 객체 6,144개가 유효했다. 별도 소유권 검사에서 각 CPU의 400개 객체가 모두 해제됐다. Claude 고정 크기의 경로 생성·조회 중앙값은 4.27→1.68µs, 가변 크기는 4.07→3.18µs였다. [렌더링 및 시간 측정](verification/2026-11-26/macos-provider-glyphs.json)

활동 기록 파서는 Apple Silicon과 Rosetta 각각 24,800개 입력에서 같은 결과를 냈다. 10,080개 합성 기록 전체를 메모리에서 해석하는 시간은 Codex 258.90→18.12ms, Claude 267.76→25.82ms였다. Copilot 공식 응답 처리에서는 각 CPU에서 718개를 비교했다. Rust가 421개, 기존 Foundation 경로가 297개를 처리했다. 호환 처리가 필요한 입력은 직전 후보 5.92µs, 새 후보 6.15µs였다. [활동 기록](verification/2026-11-26/macos-activity-field-parsers.json) · [Copilot 응답](verification/2026-11-26/macos-copilot-quota-response.json)

iPhone 17 Pro, iOS 26.4.1 시뮬레이터에서 `7b13d53`의 XCTest 48건이 통과했다. 이후 추가한 푸시 등록 재시도에는 각 CPU의 720개 전체 Task 결과와 기기·시뮬레이터 라이브러리 빌드가 있다. 로컬 workerd에서 릴레이 상태 7단계, 가상 APNs 응답과 SQLite 기록을 대조했다. 준비된 기기 8대의 처리 시간은 기존 JS 1,216µs, 동일한 중복 읽기를 제거한 JS 894µs, Wasm 960µs였다. 실기기 푸시 수신은 미검증 상태다. [시뮬레이터 결과](verification/2026-11-26/ios-7b13d53-tests.json) · [등록 시나리오](verification/2026-11-26/ios-push-registration.json) · [릴레이 측정](verification/2026-11-26/relay-push-starter.json)

같은 Mac의 ad hoc arm64 Release 두 개에서 노치를 접고 45초 기다린 뒤 120초씩 관찰했다. 화면이 잠겨 있던 첫 두 쌍에서 기존판 CPU는 0.845%, 0.920%, 후보는 0.321%, 0.349%였다. 세 번째 쌍은 후보를 측정할 때 화면이 풀려 비교 조건이 달라졌다. 세 쌍의 RSS 중앙값은 34,766,848→42,434,560바이트, 메모리 footprint는 29,295,432→29,180,768바이트였다. 전원은 시작할 때 배터리였고 앱의 에너지 카운터와 시스템 배터리 수명은 별도 지표다. [시작·끝 잠금 상태와 6개 관측](verification/2026-11-26/macos-idle-v2141-cursor.json)

`220636c`의 제품 소스는 같은 기준으로 101,245줄, 그중 Rust는 9,149줄(9.036%)이었다. 공개 v2.1.41은 88,673줄로 Rust가 없었다. 집계는 공백·주석과 소스 내 테스트를 포함하며 기능 이관율은 별도로 검증한다. [언어별 집계와 대상 경로](verification/2026-11-26/production-source-lines.json)

### macOS 파일 검색, 프로젝트별 집계와 노치 페이지

APFS에서 v2.1.41, Swift 대조군, Rust 후보가 찾은 파일과 순서를 65개 조건에서 비교했다. Apple Silicon과 Rosetta에서 각각 모두 일치했다. 파일 8,192개를 검색한 5회 중앙값은 기존 175.77 ms, 경로 문자열을 캐시한 Swift 120.13 ms, Rust 정렬을 사용한 후보 116.39 ms였다. 경로 문자열의 반복 생성 제거가 개선의 대부분을 설명한다. [파일 검색 측정](verification/2026-11-26/macos-session-discovery.json)

실제 SQLite에서 프로젝트별 사용량과 세션 수를 함께 읽는 후보를 두 아키텍처에서 각각 168개 전체 조회 결과 및 오류와 대조했다. 65,000행에서 7회 중앙값은 기존 359.13 ms, 직전 후보 301.19 ms, 현재 후보 186.07 ms였다. 같은 프로젝트의 표시 이름이 섞인 5,000행은 각각 12.93, 10.37, 11.15 ms였다. [프로젝트별 조회 및 대조 결과](verification/2026-11-26/macos-project-analytics.json)

노치의 네 가장자리, 화면 크기·배율·하드웨어 절개, 경계에서 한 부동소수점 단위 차이, 페이지 이동과 표시 공급자를 포함한 3,962개 모델 결과가 arm64와 Rosetta에서 기존판과 같았다. 공급자 70개로 창 크기를 고정한 상태에서 페이지 용량·범위 텍스트·공급자 ID를 읽는 중앙값은 1.049 ms에서 5.48 µs로 줄었다. 후보는 페이지 용량을 캐시하고 화면에 들어갈 범위를 먼저 계산한다. 실제 창 캡처는 별도로 측정했다. 사용량이 있는 설정 창의 차트 4,056,000픽셀은 네 조건 모두 일치했다. 작은 밝은 창의 첫 캡처에는 툴바 10픽셀 차이가 있었으며 기존판 재촬영에서는 일치했다. [페이지 모델 측정](verification/2026-11-26/macos-notch-viewport.json) · [사용량 설정 화면 원본과 비교](verification/2026-11-26/populated-settings/README.md)

### 계정, 데스크톱 화면과 iPhone

공식 로그인, 사용자가 제공한 API 키, CodeRim 저장소를 계정 연결 범위로 삼았다. Windows x64와 ARM64에서 각각 70개 공급자 목록, 자격 증명이 없을 때 HTTP 요청 0건, 합성 공식 기기 로그인 응답, API 키, DPAPI 저장·복원, 기존 계정 레이블 보존을 확인했다. 두 아키텍처 모두 4개 합성 HTTP 요청을 처리했다. 이 검사는 공급자 실서버 로그인과 설치된 모든 설정 화면의 동작까지 검증하지 않는다. [계정 경계 영수증](verification/2026-11-26/windows-owned-account-boundary.json)

Windows의 MSI와 MSIX에서 실행한 실제 창과 데스크톱의 RGB를 비교한 첫 40건 중 엄격 비교를 통과한 건은 0건이었다. x64는 이미지당 52–12,639픽셀 차이가 있었고, ARM64는 소유 창의 9개 점 모두에서 데스크톱 창 소유권을 확인할 수 없었다. 이 결과는 Windows 화면 동등성의 미해결 항목이다. iOS는 별도 CI에서 iPhone 17 Pro 시뮬레이터의 49개 테스트가 전부 통과했다. [Windows 창과 데스크톱 비교](verification/2026-11-26/windows-native-client-captures.json) · [iOS xcresult 요약](verification/2026-11-26/ios-88cac4c-tests.json)

### 고정 의존성의 보안 권고

2026-11-26 OSV에서 Rust 16개 버전, NuGet 11개 버전, Swift 9개 고정 커밋을 조회했다. Swift Crypto 4.5.2에서 Apple의 High 권고 CVE-2026-86983 한 건이 검색됐다. 영향받는 제품은 CryptoExtras와 그 재노출 모듈이며 수정 버전은 5.0.3이다. CodeRim의 CodexBarCore는 Crypto 제품만 요청한다. 두 macOS 아키텍처의 Release 링크 입력과 심볼, 확인한 앱·의존성 소스에 해당 모듈·연산 참조가 없었다. 이 조회는 Swift Crypto가 4.5.2로 고정돼 있던 후보에서 수행했다. 저장소의 Dependabot 경보 API는 비활성 상태였다. [버전별 조회 결과](verification/2026-11-26/resolved-dependency-advisories.json) · [Darwin 빌드의 링크 범위](verification/2026-11-26/swift-crypto-product-scope.json) · [Apple 보안 권고](https://github.com/apple/swift-crypto/security/advisories/GHSA-jwv7-rv4f-rff2)

### 설치된 계정 설정과 Windows 화면

Apple Silicon에서 후보 앱 `9bcef61`을 4회 실행해 공급자 12개의 설정 화면을 14회 열었다. 빈 프로필의 Codex 연결 상태와 공식 CLI·API 키 안내가 기대값과 일치했다. 합성 CLI로 사용량과 실패 13건을 검사했고, Auggie 파서 결과 5,085건을 세 시간대에서 원본과 대조했다. 이 검증에 유료 계정 로그인과 배포 서명 키체인 업그레이드는 포함되지 않았다. [실제 설정 화면 및 공식 CLI 검증](verification/2026-11-26/macos-official-provider-ui.json)

Windows x64와 ARM64에서 `d9b7a57`의 MSI와 MSIX를 설치했다. 실제 설정과 DPAPI를 사용해 공백 키 거부, 저장 실패와 기존 키 보존, 재개방 후 교체·삭제 상태를 검증했다. x64에서는 980 × 720 계정 창의 705,548픽셀과 테스트용 배경에 속한 모서리 52픽셀을 모두 확인한 뒤 화면 합성 결과와 비교해 차이 0픽셀을 얻었다. ARM64의 창 캡처에서도 RGB는 일치했으나 화면 소유권을 확인한 표본은 0/9여서 해당 환경의 데스크톱 표시 결과는 미검증이다. 두 환경 모두 합성 계정을 사용했다. [설치·창·키 보존 결과](verification/2026-11-26/windows-installed-account-d9b7a57.json) · [해당 CI 실행](https://github.com/dlfkdLR/CodeRim/actions/runs/45760622130)

iPhone 대시보드는 기기·공급자·활동 상태가 바뀐 뒤 화면을 처음 표시할 때 온라인 수, 헤더, 사용량과 세션 이름을 구성한다. 합성 계정의 실제 스캐너에서 연결 해제와 재페어링을 확인했다. 시간과 온라인 점 움직임을 고정한 iPhone 17 Pro 시뮬레이터에서 여덟 화면의 접근성 요소와 스크롤이 멈춘 전체 픽셀이 공개판과 같았다. 장치 2대·공급자 2개·세션 2개의 첫 데이터 구성은 ARM64 호스트에서 공개판 430→후보 237ns였다. 시뮬레이터에서 설정을 닫고 대시보드로 돌아가는 앱 전체 CPU는 자료 규모에 따라 방향이 달랐다. [대시보드 화면·비용 검증](verification/2026-11-30/ios-dashboard-projection.json)

### 데스크톱에서 iPhone과 CLI로 보내는 데이터

Mac의 모바일 스냅샷 616개가 Apple Silicon과 Rosetta에서 각각 v2.1.41의 전체 JSON과 일치했다. 제목 공유를 켠 512개 세션을 처리하는 중앙값은 2.55 ms에서 0.276 ms로 줄었다. 같은 조건에서 세션 2개는 18.20 µs에서 18.52 µs로 소폭 늘었다. 이 측정은 데스크톱에서 발행할 내용을 만드는 시간이다. 동일 순위·시간인 세션은 기존 앱이 사용하는 해당 컬렉션의 순서를 보존한다. [전체 측정 및 정렬 대조 결과](verification/2026-11-26/macos-mobile-session-publication.json)

CLI·위젯용 파일을 발행하는 두 프로세스와 읽는 프로세스를 함께 실행했다. 각 아키텍처에서 발행 800회와 읽기 4,000회가 온전한 문서만 반환했고, 두 버전의 교차 열기 8건이 성공했다. APFS의 실제 파일에 제공자 1·8·70개를 기록하는 중앙값은 각각 178.53→146.06, 216.12→183.58, 545.95→500.42 µs였다. [파일 권한·오류·동시 발행 및 측정](verification/2026-11-26/macos-companion-file-publication.json)

### macOS 프로세스 메모리 재측정

서명이 검증된 동일 QA 번들을 격리 프로필에서 기존판·후보·후보·기존판 순으로 실행했다. 165초 시점 RSS는 각각 31.69, 73.89, 30.25, 40.53 MiB였다. 물리 메모리 부담(physical footprint)은 22.25, 21.17, 22.47, 21.89 MiB였다. 가장 높은 RSS가 관측된 실행에서 vmmap의 읽기 전용 라이브러리 상주량은 342.5 MiB였고, 두 번째 후보에서는 247.6 MiB였다. RSS와 vmmap은 집계 범위가 다르며 공유 페이지와 시스템 캐시 상태를 통제하지 않았다. 현재 측정으로 앱 메모리 개선이나 회귀 해소를 판정할 수 없다. [같은 실행 파일의 SHA-256 및 프로세스별 계측](verification/2026-11-26/macos-process-memory-4e9afb7.json)

### 사용 기록의 실제 저장과 롤백

`555b912`에서 동일 범위로 계산한 제품 소스는 104,646줄이며 이 중 Rust는 10,444줄(9.980%)이다. 이 수치는 이관한 기능의 비율로 해석할 수 없다. [집계 범위와 버전별 소스](verification/2026-11-26/production-source-lines.json)

- macOS의 기존 SQLite 트랜잭션 안에서 이벤트 묶음의 SQL 바인딩·토큰 보정·변경 건수 계산을 Rust로 옮겼다. Apple Silicon과 Rosetta에서 각각 26개 상태의 전체 테이블, 실패 시 복구 및 다른 버전으로 재개한 결과가 일치했다. 4,096행 저장 중앙값은 Codex 10.85→7.08 ms, Claude 14.48→9.52 ms였다. 별도 27쌍 측정에서 32행 Claude는 쌍별 중앙값이 6.28% 늘었고 그중 15쌍이 더 느렸다. 공개 v2.1.41 서명 앱→QA 후보→공개 앱을 실제 실행해 추가한 100·25·8토큰과 최종 누적 133, 원래 체크포인트 및 DB 무결성을 확인했다. [전체 데이터·실패·시간 비교](verification/2026-11-26/macos-sqlite-event-ingestion.json)
- 같은 Mac에서 사용 기록 파일의 인증된 구간을 읽는 Rust 경로는 읽을 때마다 하나의 버퍼를 재사용한다. 기존과 신규 HMAC 형식, 취소와 짧은 읽기 이후의 진행 상태를 담은 845개 결과가 각 아키텍처에서 원본과 같았다. 별도의 C 호출자도 아키텍처마다 52건을 확인했다. 최종 16 MiB·현재 형식은 8.99→8.50 ms, 두 형식을 함께 계산하면 17.20→15.33 ms였다. 64 KiB·두 형식은 62.4 µs였던 직전 후보보다 75.7 µs로 늘었고 공개 소스는 75.1 µs였다. 같은 호스트의 별도 측정과 함께 원본 표본을 남겼다. [읽기 경계·측정·공개 앱 복원](verification/2026-11-26/macos-usage-prefix-fingerprint.json)
- Windows x64·ARM64와 Mac의 .NET 드라이버에서 각각 사용 기록 저장·복구 18건의 결과가 일치했다. Windows의 4,096행 저장에서 두 CPU 모두 약 3.21 MB 적게 할당했다. x64의 Codex·Claude는 각각 187.26→177.51 ms, 182.97→172.27 ms였다. ARM64는 111.26→116.09 ms, 122.28→111.79 ms로 방향이 달랐다. 데이터 변환과 SQL 매개변수 재사용의 효과를 분리하기 위해 관리 코드 측정도 포함했다. [네이티브 Windows 측정](verification/2026-11-26/windows-event-writes-555b912.json)
- Windows의 데스크톱→모바일 발행은 양쪽 CPU에서 각각 198개 전체 스냅샷이 원본과 같았다. 제목을 공유하는 4,096개 세션에서 x64는 2.446→0.122 ms, ARM64는 2.013→0.118 ms였다. Mac의 CLI·위젯 발행은 비활성 공급자까지 매번 JSON으로 미리 인코딩하던 일을 줄였다. 70개 중 하나만 활성일 때 329.25→36.03 µs였고, 모두 활성일 때의 개선은 확인되지 않았다. [Windows 모바일 발행](verification/2026-11-26/windows-mobile-sessions-9bcef61.json) · [Mac 카탈로그 전체 대조](verification/2026-11-26/macos-companion-provider-projection.json)

Windows 계정 설정 원본·후보의 980×720 전체 WGC 프레임은 x64·ARM64에서 각각 변경 0픽셀이었다. x64는 동일 창과 테스트 배경이 차지하는 실제 화면의 BGR 값도 일치했다. ARM64에서 두 창의 WGC 프레임은 같았고 실제 화면 소유권이 0/9여서 그 화면의 물리 합성 결과는 계속 미검증이다. [화면별 해시·창 소유권](verification/2026-11-26/windows-account-windows-f21e863.json) · [Windows CLI 종료 및 재시도](verification/2026-11-26/windows-watch-fix-f21e863.json)

### Windows 설정 17개 화면과 노치 렌더링

공개판과 `95d9e48`에서 동일한 합성 계정·사용량 상태를 열었다. x64와 ARM64 모두 17개 창의 Windows Graphics Capture 클라이언트 이미지가 픽셀 단위로 같았다. Codex 설정에서 앞선 후보의 120,213픽셀 차이가 사라졌다. 두 아키텍처에서 키보드로 접근한 Switch가 계정 창을 열었다. x64는 실제 화면 합성도 17/17 일치했다. ARM64는 전경 소유권 확인이 0/9여서 실제 화면 비교가 가능한 창은 0/17개였다. [화면별 해시와 계정 전환](verification/2026-11-26/windows-settings-capture-95d9e48.json)

두 Windows 작업에서 각각 노치의 WPF 경로 1,680개와 래스터 128개가 공개판과 일치했다. 같은 모양을 다시 그리는 프레임은 3,632→0바이트, 애니메이션 프레임은 3,656→1,840바이트를 할당했다. x64의 프레임 구성 중앙값은 각각 16,140→84 ns와 16,576→8,652 ns였다. 이 측정은 기하 생성 구간에 한정된다. [네이티브 WPF 원자료](verification/2026-11-26/windows-notch-geometry-95d9e48.json)

같은 커밋에서 사용량 4,096행 저장은 x64에서 Codex 130.16→113.25 ms, Claude 121.18→114.47 ms였다. ARM64에서는 각각 132.80→114.90 ms와 127.14→116.20 ms였다. 0·1행의 소요 시간은 경우에 따라 달랐고 관리 힙 할당은 56~64바이트 늘었다. [두 플랫폼의 저장 및 복구 측정](verification/2026-11-26/windows-event-writes-95d9e48.json)

### macOS 공식 Auggie 사용량과 설정 연결 안내

공식 Auggie CLI 출력 중 사용량과 잔여량을 Rust에서 읽는다. 날짜는 네이티브 포매터를 사용한다. Apple Silicon과 Rosetta Intel에서 각각 합성 출력 5,412건이 기존 구현과 일치했다. 국제 표제, Unicode 숫자와 날짜 슬래시의 경계도 비교했다. 실계정 사용량과 네트워크 지연은 이 측정에 포함되지 않는다. [파싱 표본과 시간](verification/2026-11-26/macos-auggie-official-quota.json)

Command Code는 현재 검증한 공식 연결 경로가 없어, 제공자 설정과 노치 양쪽에서 해당 제한을 표시한다. 실제 제공자 객체를 조회하는 테스트와 연결 관련 테스트 12개가 로컬에서 통과했다. macOS 네이티브 비교 작업은 얕은 체크아웃에서도 `v2.1.41` 태그를 가져와 공개판 SHA를 검증한다. 이 방식의 새 로컬 체크아웃에서 전체 Apple 비교 스크립트가 통과했다.

성능·계정 상태의 후속 검증에서 Windows x64·ARM64의 MSI·MSIX 네 조합 모두 Ollama 설정 9개가 통과했다. 공백 교체, 저장 실패, 초안 폐기, 저장·삭제 후 다른 패널을 거쳐 다시 열 때의 실제 화면을 확인했다. [설치 조합별 결과](verification/2026-11-26/windows-ollama-settings-reopen-313a4b2.json)

### macOS 세션별 사용량과 공식 Ollama 응답

기존 Rust 이벤트 조회에서 세션 순서·모델별 사용량·프로젝트·자식 세션 수까지 계산한다. 같은 세션이 도중에 프로젝트를 옮기거나 기존 문자열 비교 규칙이 필요한 DB는 같은 읽기 트랜잭션에서 기존 SQL을 사용한다. Apple Silicon·Rosetta Intel에서 각각 공개판의 전체 통계 276개가 일치했다. 독립 시험에서는 각 아키텍처의 80개 조건, Apple Silicon의 실제 진입점 60개와 경계 16개가 일치했다. 시간대, 부모 순환, 65,537개 세션과 그룹의 기존 SQL 복귀도 포함한다. 합성 65,000행 전체 통계의 로컬 중앙값은 공개판 309.26 ms, 직전 Rust 후보 149.97 ms, 새 후보 58.18 ms였다. [조회 조건과 개별 시간](verification/2026-11-26/macos-sqlite-session-analytics.json)

공식 Ollama 사용량 응답에서 월·주·세션·모델별 할당량을 읽는다. Apple Silicon과 Rosetta Intel에서 각각 합성 응답 2,738개, 별도 검토자가 만든 Swift 비교 1,333개가 공개판과 같았다. 같은 합성 HTTP 응답 7개로 실제 요청 진입점의 값과 오류를 확인했다. 3모델 응답은 6.31→0.79 µs였고, 이스케이프 문자열의 기존 Foundation 경로는 2.94→2.99 µs였다. [공식 응답 재생 결과](verification/2026-11-26/macos-official-ollama-quota.json)

활동 화면에서 찾는 JSONL 줄만 선택해 Swift에 전달한다. 두 아키텍처에서 공개판과 완성 줄·보관 데이터 비교 50개 및 기존 증분 커서 469개가 같았다. 독립 시험은 각각 100개 파일 조건과 27개 파일 디스크립터 조건을 다뤘다. 읽는 도중 취소·절단·경로 교체 및 1 MiB 줄 경계의 결과가 일치했다. 합성 49,152줄 중 4,916줄을 고르는 시간은 Apple Silicon에서 공개판 99.54 ms, 직전 Rust 후보 83.23 ms, 새 후보 3.41 ms였다. [대상 파일·실패·성능 원자료](verification/2026-11-26/macos-activity-transcript-filter.json)

같은 방식으로 집계한 `498c4c0`의 제품 소스 106,118줄 중 Rust는 11,597줄(10.928%)이다. 기능별 이관 및 검증 여부는 각 항목의 결과를 사용한다. [언어별 집계](verification/2026-11-26/production-source-lines.json)

### macOS 의존성, 수집기 및 Ollama 로컬 모델

후보 `ea24faa`에서 Swift Crypto를 Apple의 수정판 5.0.3으로 고정했다. 나머지 8개 의존성의 커밋은 같고, 수정 커밋으로 OSV를 다시 조회했을 때 해당 권고가 검색되지 않았다. 새 체크아웃과 기존 캐시 양쪽에서 Universal 앱이 빌드됐고 각각 CLI 비교 246쌍·프로세스 검사 116건이 통과했다. arm64와 Rosetta x86_64에서 SHA-256, HMAC, AES-GCM, P-256 서명과 P-384 키 합의도 확인했다. [의존성·빌드·롤백 검증](verification/2026-11-26/macos-swift-crypto-5.0.3.json) · [Apple 보안 권고](https://github.com/apple/swift-crypto/security/advisories/GHSA-jwv7-rv4f-rff2)

공개판과 `555b912`를 같은 Mac에서 서로 다른 합성 프로필로 실행했다. 3,600.88초 동안 61번 파일을 갱신했고 매번 두 DB의 이벤트별 토큰, 누계, 체크포인트, 스키마와 무결성을 확인했다. 마지막 상태는 61개 이벤트·239토큰·17,534바이트 위치였다. 같은 Mac에서 동시에 실행한 한 시간의 관찰로, 시스템 배터리 사용 시간은 별도 검증 대상이다. [수집 시점별 결과와 프로세스 카운터](verification/2026-11-26/macos-collection-soak-555b912.json)

백그라운드 Codex 수집기는 여섯 가지 이벤트 표식을 Rust에서 찾아 기존 JSON 해석기에 전달한다. 두 아키텍처에서 각각 공개판과 3,523개 입력 및 전체 가져오기 3개가 일치했다. 독립 시험에서는 6,737개 입력을 비교했고, DB를 다시 여는 9단계에서 7개 테이블과 표시 수치가 같았다. 실제 수집 한 번의 중앙값은 드문 일치에서 직전 후보 48.73→18.29 ms, 혼합 입력에서 33.71→16.69 ms, 일치가 많은 입력에서 41.36→39.42 ms였다. [수집기 비교와 재개방 결과](verification/2026-11-26/macos-import-line-selection.json)

공식 Ollama 로컬 `/api/ps`의 표시 이름과 메모리 크기는 Apple Silicon과 Rosetta Intel에서 각각 공개판과 2,603개 모델 목록이 일치했다. 각 버전에서 합성 루프백 서버에 3,120회 요청했고, 16모델은 233.51→212.57 µs, 64모델은 296.65→230.57 µs였다. 빈 목록의 시간 차이는 일관되지 않았고, Unicode 호환 입력의 파서 시간은 약 0.16 µs 늘었다. [로컬 HTTP 및 표시값 비교](verification/2026-11-26/macos-ollama-resident-models.json)

### macOS 활동 판독과 Windows 설정 통계

Claude 활동 판독기는 노치에서 턴 상태·모델·대기 지시를 확인할 때 64 KiB의 줄 경계를 재사용한다. 두 아키텍처에서 29개 파일 상태와 실제 모니터의 중단·재시작을 확인했다. 독립 시험 819개도 각각 공개판과 같았다. 직전 후보 대비 첫 조회는 도구가 없는 파일에서 8.138→0.778 ms, 드문 도구에서 7.970→5.016 ms였다. 캐시 적중은 34.373→34.665 µs였다. [판독기 검증·측정](verification/2026-11-26/macos-claude-activity-tail.json)

공식 Codex app-server가 중간 알림을 여러 번 보내면 누적 출력을 검사해 한도 응답을 선택한다. Apple Silicon·Rosetta에서 1,926개 입력이 각각 공개판과 일치했다. 합성 자식 프로세스가 즉시 알림 8,192개를 보낼 때 응답 선택 구간은 93.66→6.86 ms, 프로세스 전체는 266.8→157.9 ms였다. 첫 측정에서 즉시 전송한 1,024개의 전체 시간은 55.2→58.8 ms였다. 이후 같은 두 버전의 순서를 바꾼 9쌍에서는 1,024개가 53.37→43.58 ms, 8,192개가 264.02→158.31 ms였다. 0~128개 알림에서는 개선 방향이 일정하지 않았다. [응답·오류 및 합성 프로세스 시간](verification/2026-11-26/macos-official-app-server-response.json)

Windows의 4,096행 혼합 비용 집계는 `cf60d32`의 실제 CI에서 공개판 대비 x64 635.1→213.2 µs, ARM64 422.4→190.1 µs였다. x64 관리 힙 할당은 122,184→1,992바이트였다. 두 아키텍처 모두 합성 SQLite의 1,481개 비교가 일치했다. 모델 이름 8,300개가 모두 다른 조건에서도 페이지 분할 후 두 플랫폼의 할당량이 감소했다. [네이티브 Windows CI 측정](verification/2026-11-26/windows-analytics-costs-cf60d32.json) · [CI 실행](https://github.com/dlfkdLR/CodeRim/actions/runs/45772092752)

Windows 설정의 세션 제목 조회는 이미 확인한 이름을 먼저 사용하고 나머지를 전체 기록 한 번에서 찾는다. Mac의 .NET으로 실제 뷰 메서드에서 1,084개 화면 상태·5,094개 이름을 비교했다. 별도 시험에서는 16,384행의 세션 192개를 펼칠 때 이름 조회에 필요했던 이벤트 열거가 3,145,728→16,384건이었다. [로컬 뷰 메서드의 비교 범위](verification/2026-11-26/windows-settings-session-names-local.json)

같은 뷰 메서드를 `d8396c0`의 Windows x64·ARM64 CI에서 실행했다. 각 환경에서 1,084개 상태와 5,094개 이름이 v2.1.41과 일치했다. 이름이 정해지지 않은 세션 256개를 기록 16,384건에서 찾는 중앙값은 x64 28.477→0.705 ms, ARM64 27.563→0.731 ms였다. 관리 힙 할당은 두 환경 모두 222,432→29,656바이트였다. [네이티브 측정 및 아티팩트](verification/2026-11-26/windows-settings-session-names-d8396c0.json) · [CI 실행](https://github.com/dlfkdLR/CodeRim/actions/runs/45774426784)

같은 제품 소스 범위에서 `412db5f`는 106,971줄 중 Rust 12,101줄(11.312%)이다. [언어별 소스 집계](verification/2026-11-26/production-source-lines.json)

과거 DB 버전 2·7을 올릴 때 예전 식별자를 읽고 SHA-256으로 다시 쓰는 순서를 Rust로 이관했다. SQLite가 원래 사용하던 트랜잭션에서 SQL 문을 재사용한다. 두 아키텍처의 기존 스키마 0~18 및 오류·재개방 48개 조건에서 공개판의 결과가 같았다. 독립 시험에서는 아키텍처별 DB 24개와 트리거 기록 775행을 대조했고, 두 행 변경 뒤 의도적으로 실패시킨 DB는 롤백 후 재시도가 가능했다. 식별자 2,048개에서는 스키마 2→3이 공개판 263.25 ms→직전 후보 184.78 ms→새 후보 176.61 ms, 7→8이 46.08→6.68→3.78 ms였다. 빈 v2 DB는 공개판 0.47 ms, 후보 0.52 ms였다. [과거 데이터·오류·성능 검증](verification/2026-11-26/macos-sqlite-legacy-identities.json)

### macOS Claude 집계 시작 시점 이전의 메시지 처리

Claude 메시지의 첫 기록이 사용량 집계 시작 시점보다 이르면, 나중에 같은 메시지의 스트리밍 기록이 도착해도 집계에서 제외한다. `ed154274`는 제외 키를 저장하고 사용량 DB에서 기존 이벤트를 지우는 두 작업을 같은 트랜잭션에서 Rust로 처리한다. 공개 v2.1.41·직전 후보·새 후보의 DB를 단계마다 다시 열어 Apple Silicon과 Rosetta에서 총 102회 비교했다. 독립 시험에서도 각 아키텍처의 12가지 조건에서 저장값과 오류가 일치했고, 쓰기 실패 뒤 롤백·재시도를 확인했다.

Apple Silicon에서 키 4,096개를 처음 제외하는 커밋의 중앙값은 공개판 18.41 ms, 직전 후보 18.31 ms, 새 후보 9.32 ms였다. 같은 키를 다시 처리할 때는 각각 12.85 ms, 12.60 ms, 3.82 ms였다. 키 1개를 처음 제외할 때는 각각 186 µs, 206 µs, 190 µs였다. [합성 DB 검증·아키텍처별 측정 요약](verification/2026-11-26/macos-sqlite-claude-cutoff.json)

### macOS 노치 세션 토큰과 복원된 사용 기록

노치가 표시되는 동안 5초 타이머가 세션별 토큰 합계를 갱신한다. `bbe0b74`는 수집기가 사용하는 Rust 인코더로 같은 SHA-256 조회 키를 만든다. 독립 시험에서 Apple Silicon·Rosetta 각각 3,577개 합계가 v2.1.41과 일치했다. Apple Silicon에서 Codex 세션 8개를 읽는 중앙값은 260→114 µs, 128개는 3.049→0.543 ms였다. 첫 측정에서 세션 1개는 130→175 µs였고, 한 세션만 336회씩 측정한 중앙값은 100→81 µs였다. 이 시간에는 SQLite 열기·집계·닫기가 포함된다. [아키텍처별 측정과 시험 범위](verification/2026-11-26/macos-notch-token-lookups.json)

WAL 형식의 사용 기록을 체크포인트 후 복사하거나 SQLite 백업에서 복원하면 `-wal`·`-shm` 파일이 없을 수 있다. 쓰기 가능한 CodeRim 폴더에서 v2.1.41은 DB를 연 뒤 첫 조회에서 `SQLITE_CANTOPEN`을 받아 41토큰이 든 합계를 비워 두었다. `f8cf98a`는 기존 DB를 SQLite의 정상 잠금 아래 쿼리 전용으로 열어 41을 반환했다. 종료 시 자동 체크포인트를 끈 덕분에 기록 프로세스가 비정상 종료한 뒤에도 합계를 읽으면서 본파일과 WAL의 커밋된 바이트를 보존했다. 잠금 파일이 없고 폴더에 쓰기 권한도 없을 때는 합계를 비워 둔다. Apple Silicon과 Rosetta에서 각각 별도 기록 프로세스 9개와 동시에 310회 조회했고, 41에서 95까지 커밋된 합계만 관측했다. [복원 조건·파일 권한·동시 조회 결과](verification/2026-11-26/macos-notch-token-lookups.json)

### macOS 기본 패키지와 첫 노치 표시

`Scripts/build_release.sh`를 사전 빌드 입력 없이 실행해 Universal 2 GUI·위젯·CLI를 만들었다. ZIP(25,932,311바이트)과 DMG(29,321,499바이트)에서 각각 설치한 세 실행 파일의 해시가 일치했다. GUI 실행 파일은 공개판 109,470,416바이트, 후보 56,284,336바이트였고 두 CPU 슬라이스의 UUID가 보관한 dSYM과 일치했다. 설치한 Rust CLI의 출력·종료 상태를 Swift 기준과 246회 대조했고 제품 CLI 검사 116개가 통과했다. 공개판→후보→공개판에서 같은 사용량 DB를 열었고, 백업을 복원한 독립 경로에서도 133토큰이 재현됐다. 실패를 주입한 재빌드는 직전 앱을 보존했다. 통합 커밋 `8df12cc`에서도 기본 명령으로 빌드하여 두 아키텍처의 Rust 심볼·CLI 실행 및 ad-hoc 서명 무결성을 확인했다. [패키지·설치·복구 기록](verification/2026-11-26/macos-standard-package.json)

첫 측정 7쌍에서 공개판→후보의 노치 관측 중앙값은 새 프로필 186.33→226.24ms, 재실행 181.98→205.97ms였다. 같은 바이너리와 잠긴 AC 전원 Mac에서 관측 방식을 교차한 8쌍은 기존 도구로 180.58→178.31ms와 180.04→179.20ms, 상주 도구로 137.37→133.99ms와 137.18→134.77ms였다. 기존 도구는 매번 새 CoreGraphics 프로세스를 띄웠고 최종 한 번의 관측에 약 33ms를 썼다. 최초 후보 지연의 원인을 소급해 특정할 수 없다. 서명된 공개판과 같은 소스의 ad-hoc판을 포함한 총 150회 실행에서 관측한 지점은 WindowServer의 첫 노치 등록이다. 잠금 해제한 사용자 입력, OS 콜드 캐시, 배터리 지속 시간은 이 측정의 범위 밖이다. [관측 방식·원본 해시·CPU 타임스탬프](verification/2026-11-26/macos-first-notch-observation.json)

### macOS 증분 빌드와 릴레이 패키지

기본 macOS 개발 명령으로 빌드한 GUI에 Rust 심볼 83개가 있었고, 계정·노치·사용량 XCTest 10개가 통과했다. 수동으로 지정한 정적 라이브러리의 이름과 수정 시간을 보존한 채 내용을 바꾸면 이전 SwiftPM 실행 파일이 계속 이전 값을 반환했다. GUI와 위젯을 아카이브 내용의 SHA-256에 따라 링크한 뒤 같은 조건에서 실행 결과가 41→42→41로 바뀌었고, 실제 위젯의 arm64·x86_64 기계어에서도 세 값이 확인됐다. 릴리즈 정책 테스트의 네 가지 시나리오는 Universal 2 테스트 입력으로 기본 빌드와 앱캐스트 생성을 끝까지 실행했다. 정식 하네스는 패키징 CI 입력 변경을 `REJECT`, 증분 빌드 후속 검토를 `INCONCLUSIVE`로 기록했다. [네이티브 빌드·정책 테스트](verification/2026-11-26/macos-standard-build-links.json)

릴레이의 기본 Wrangler 패키지는 공급자 선택, 데스크톱 상태 조회, 푸시 시작 시점 계산을 담당하는 5,164바이트 Wasm을 포함한다. 고정된 Rust 컴파일러의 재빌드 결과와 패키지의 바이트가 일치한다. 로컬 workerd에서 같은 SQLite 저장소를 공개판→후보→공개판→후보로 열어 고정한 공급자와 세대·화면 버전을 대조했다. 독립 시험에서도 별도 프로세스 5개, 계정 2개, 데스크톱 3개에 보낸 요청 44개에서 계정별 기록이 보존됐다. 양쪽 모두 외부 호출은 0회였다. 일반 릴레이 테스트 101건이 통과했다. 하네스의 정식 판정은 `MobileRelay/package.json`의 빌드 명령 추가에 따른 `REJECT`다. [패키지·롤백·검증 범위](verification/2026-11-26/relay-default-package.json)

### 일반 설치본의 CLI와 화면 표시 비용

Windows x64 Server 2025와 Windows 11 ARM64에서 기본 패키지의 Rust CLI, 공개 v2.1.41 MSI → 후보 → 공개판, 기존 프로필 보존, MSIX의 두 CLI 별칭과 앱 제거가 통과했다. 검사 15개를 마친 뒤 성공을 기록하도록 수정한 후 양쪽 MSI 영수증의 완료 값도 참이었다. 설치 크기는 x64에서 210,192,960→211,245,889바이트, ARM64에서 213,780,552→214,752,081바이트였다. 작은 공개 CLI와 별도 관리 호스트를 함께 설치한 결과다. [CI 45785185955 및 설치 파일 무결성](verification/2026-11-26/windows-standard-cli-installation.json)

기존 동반 스냅샷이 UTC를 `Z`로 표기하면 Windows CLI는 .NET에 렌더링을 위임했다. Rust가 100나노초 단위로 해석하고 출력 형식을 보존하도록 수정했다. macOS의 동일 호스트에서 공개 .NET CLI와 직접 비교한 날짜·지역별 자료와 표준·예외 입력의 종료 코드가 일치했다. 네이티브 Windows 시간 측정은 별도 CI에 기록한다. [날짜·출력 비교](verification/2026-11-26/windows-cli-utc-normalization.json)

macOS의 일반 패키지에 포함된 Claude 상태줄 도우미는 공개 stdin을 읽어 사용자가 지정한 CodeRim 저장 경로에 기록한다. 두 아키텍처에서 정식 도우미와 문서 384개 및 위치·인자 7개를 비교했다. 별도의 검토에서도 아키텍처마다 실제 파일 갱신 66회에서 내용·권한·출력이 일치했다. 일반 설치본의 Universal 2 도우미 크기는 341,600→137,168바이트였다. [보호 경로·수치 정밀도·프로세스 계측](verification/2026-11-26/macos-installed-status-line.json)

macOS 메뉴와 분석 화면의 사용 한도 정렬은 기본 주간 한도를 앞에 두고, 시간이 같으면 기존 Foundation 이름 비교와 ID 순서를 사용한다. 공개판과 비교한 648개 배열 및 독립 입력 4,480개의 표시 순서가 두 아키텍처에서 일치했다. Apple Silicon 6개 창 정렬 중앙값은 1.36→0.95µs였다. 분석 화면의 추정 비용은 차트 전체에서 이미 준비한 모델 요금을 재사용한다. 30일·8모델 차트에서 2.48→2.09ms였고, 별도 비교에서는 아키텍처마다 1,004행의 금액과 제외 순서가 일치했다. [표시 순서](verification/2026-11-26/macos-quota-menu-order.json) · [비용 차트](verification/2026-11-26/macos-chart-cost-display.json)

iPhone 앱과 Live Activity의 일반 Xcode 빌드는 이제 Rust 정책을 링크한다. 공개 소스를 같은 Xcode로 빌드한 기기용 번들은 1,583,244바이트, 초기 Rust 기본 빌드는 2,244,212바이트, 최종 후보는 1,548,460바이트였다. 컴파일된 확장 실행 파일만 비교하면 공개판보다 184바이트 크다. 후보에서 iPhone 17 Pro 시뮬레이터 테스트 56개, 같은 기기에서 공개판 테스트 49개가 실패·건너뜀 없이 통과했다. 하네스의 기본 Xcode 연결 판정은 CI 입력 변경으로 `REJECT`, 용량 최적화 판정은 `INCONCLUSIVE`였다. [아카이브·심볼·XCTest 및 공급자 토글](verification/2026-11-26/ios-default-device-footprint.json)

### 재실행 수집기, Live Activity 연결 ID 및 Windows 설치 크기

macOS에서 사용량 DB를 열어 128개 합성 파일의 체크포인트를 다시 읽었다. Apple Silicon의 한 번 갱신 중앙값은 공개판 10.93ms, 직전 후보 5.55ms, 준비된 SQLite 문을 재사용한 후보 4.80ms였다. Intel 실행 파일을 Rosetta에서 돌렸을 때는 18.51→7.35→6.39ms였다. 합계는 각 실행에서 21,312토큰이었다. 새 파일 첫 수집의 직전 후보 대비 개선은 일관되지 않았다. 실제 수집기·DB XCTest 63개와 Rust 테스트 55개가 통과했고, 독립 검토는 아키텍처마다 재개방·잠금·재시도·스키마 복구를 포함한 966개 관측값을 비교했다. [수집기·DB 비교와 측정 범위](verification/2026-11-26/macos-collector-checkpoint.json)

iOS는 CodeRim이 발급한 연결 ID의 SHA-256 결과를 Rust에서 기존 소문자 문자열로 바꾼다. 공개판과 아키텍처마다 ID 4,112개, 연결 전환·늦은 응답 등 탐색 시나리오 12개의 결과가 일치했다. Apple Silicon 호스트에서 ActivityKit 전송을 대역으로 바꾼 탐색 한 번은 32.25→6.32µs였다. 새 기기용 미서명 아카이브는 1,549,260바이트였다. 기존 외부 라이브러리를 지정해 다시 빌드하는 경우도 확인했다. 하네스는 고정한 Xcode 설정 파일의 변경을 REJECT로 기록했다. [연결 ID·탐색·기기용 바이너리](verification/2026-11-26/ios-activity-connection-id.json)

Windows 패키징 실험에서는 설치기 전용 암호화 라이브러리를 CLI 전용 호스트에서 제외하고 GUI와 업데이트 도구에 보관했다. CI 45788826007에서 공개 v2.1.41 대비 설치 크기가 x64 4,102,637바이트, ARM64 4,184,549바이트 줄었다. 두 아키텍처에서 MSI 업그레이드·원복, MSIX 설치 및 CLI 별칭 검사가 통과했다. ARM64 설치 직후 최초 한 번의 호스트 실행은 4.06→4.69초였다. 날짜 출력 시간의 이 회차 기준은 마이그레이션 소스의 관리 CLI다. 별도의 CI 45791925630이 공개 MSI의 실행 파일을 직접 측정한다. [패키징 실험](verification/2026-11-26/windows-private-cli-size-experiment.json) · [UTC 날짜 출력과 기준 실행 파일](verification/2026-11-26/windows-cli-utc-native-source-comparison.json)

같은 제품 소스 집계 기준으로 876a7da의 108,038줄 중 Rust는 12,869줄(11.912%)이다. Swift 46,594줄과 C# 43,700줄에는 아직 이관할 제품 로직 및 기존 플랫폼 UI가 있다. [언어별 소스 집계](verification/2026-11-26/production-source-lines.json)

### 수집 재생, 진단 보관과 릴레이 백그라운드

macOS 수집기는 집계할 행과 다음 커밋 경계를 Rust에서 찾는다. Apple Silicon에서 집계 대상이 드문 28,002줄의 전체 갱신이 직전 후보 18.83→11.61ms, 혼합 로그가 22.00→20.11ms였다. Rosetta에서 모든 줄이 집계 대상이면 126.12→126.38ms였다. 공개판과 비교한 재생 9단계, 커밋 실패·재시도 4종, 별도로 만든 실행 36회에서 체크포인트와 영속 데이터가 일치했다. 통합 커밋에서 기존 수집기·DB·갱신 XCTest 58개 및 Rust 작업공간 테스트 60개가 통과했다. [재생 입력·대조 결과](verification/2026-11-26/macos-collector-replay-batches.json)

진단 로그의 opt-in 설정, UTC 이벤트 문구, 1MiB 회전 기준과 소유자 전용 권한을 두 아키텍처에서 공개판과 대조했다. macOS의 빈 보관 디렉터리가 있으면 정상적으로 회전한다. 같은 이름의 폴더에 파일이 있으면 내용을 보존하고 이번 진단 기록을 건너뛴다. 독립 검토에서 동시 회전과 부분 쓰기 실패 후 후속 append를 확인했다. 아카이브 복구를 포함한 마지막 측정에서 로그 300건의 Apple Silicon 중앙값은 공개판 83.69ms, 후보 46.64ms였다. 이 값에는 새 프로세스 실행 시간이 포함된다. [파일 권한·중단 복구·측정 원자료](verification/2026-11-26/macos-diagnostics-rotation.json)

릴레이는 Live Activity 시작·갱신에 필요한 기기 상태를 이미 읽은 행에서 Rust로 계산한다. 전화 8대·컴퓨터 12대·공급자 64개를 둔 Node SQLite에서 한 번 알람 처리 중앙값은 공개판 9.60ms, 직전 후보 4.91ms, 후보 2.55ms였다. 삭제된 기기와 이전 형식의 숫자 문자열도 비교했다. 로컬 workerd의 독립 4계정 검사는 저장소를 다시 열고 4단계를 재생해 상태·예약·모의 APNs 전달 10건이 일치했다. 전체 공개판과 후보의 별도 workerd 시간은 전화 1대에서 518→536µs, 8대에서 1,162→700µs였다. [릴레이 상태·저장소·알람 검증](verification/2026-11-26/relay-background-activity-state.json)

통합 커밋 f50fd5c에서 일반 macOS 빌드 명령으로 만든 ZIP은 25,885,679바이트, DMG는 29,271,673바이트였다. 두 파일을 독립적으로 설치한 뒤 앱·위젯·CLI 실행 파일의 해시와 서명을 확인했다. 각 설치본의 CLI 검사 116개가 통과했다. 원본 공개 앱→후보→원본 공개 앱으로 같은 합성 DB를 다시 열고 백업 복원 경로도 대조했다. [패키지별 해시·실행 파일·복구 데이터](verification/2026-11-26/macos-installed-f50fd5c.json)

Windows 대시보드의 Claude 스캐너에서 최초 세션·부모 순서, 가장 이른 시각의 원래 오프셋, 가장 최근 프로젝트 및 이름 동률 처리를 Rust로 이관했다. Apple Silicon의 .NET 런타임에서 공개판과 실제 스캐너를 대조했고, 독립 입력 665개(1,299,658행)와 7개 전체 스캔 단계가 일치했다. 동률 시각이 있는 65,536행·128세션에서 기존 3.39ms→후보 1.31ms였다. 같은 65,536행·128세션을 Windows x64 및 ARM64의 CI에서 실행한 중앙값은 각각 5.370→1.728ms, 6.223→1.755ms였다. 두 실제 Windows 스캐너의 720행·48세션 결과도 원본과 일치했다. [Windows 실행 기록](verification/2026-11-26/windows-scanner-sessions-native-b8b77be.json) [스캐너 및 네이티브 ABI 대조](verification/2026-11-26/windows-scanner-session-projection.json)

macOS 설정은 Rust에서 선택한 화면·공급자와 창의 열림 상태를 보관한다. AppKit 메뉴로 첫 열기·닫기·재열기를 실행한 11개 상태가 일치했다. 앱 내부의 접근성 관찰 64건과 내용이 표시된 1960×1360 이미지 7쌍이 일치했다. 잠긴 콘솔에서 실제 키보드 포커스와 합성 화면 비교는 보류했다. 창을 다시 여는 중앙값은 63.40→60.41ms, 공급자 이동은 32.31→32.48ms였다. [설정 창의 비교 범위와 측정](verification/2026-11-26/macos-settings-navigation.json)

로그인한 Apple Silicon Mac에서 공개판과 `6976d0ff`의 설정 창을 열고 방향키로 Usage와 General 사이를 이동했다. Tab으로 Device name 입력란에 들어가 합성 기기명을 바꾸고, 접근성 누르기 동작으로 사용량 표시 스위치 두 개를 조작했다. 창을 닫았다 같은 메뉴로 다시 열고, 별도 프로세스에서도 편집값과 체크 상태를 확인했다. 14개 단계의 포커스·표시 상태, 접근성 노드 관찰 805개씩, 독립 도메인에 저장한 설정 5개가 일치했다. 키 입력은 대상 프로세스에 직접 전달했으며 시스템 전체 키보드 탐색은 꺼져 있었다. [상태별 포커스·저장값과 비교 범위](verification/2026-11-27/macos-settings-keyboard-journey.json)

독립 재실행에서 공개판은 처음부터 저장값을 복원했다. 후보는 처음에 창을 다시 연 뒤 종료하기 직전 기기명이 빈 값이 되었고, 새 프로세스에서도 빈 값이 보였다. 후보부터 다시 실행해 재열기 직후 여섯 차례를 추가 관찰한 비교에서는 양쪽 모두 기기명을 유지했고, 14개 단계의 상태와 접근성 노드가 일치했다. 첫 후보 실행에서 빈 값을 쓴 원인은 아직 확인되지 않았다.

릴레이가 Live Activity에 표시할 세션을 고르는 Rust 경로를 2,610개 입력 및 별도 4,104개 대조 사례에서 검사했다. 순위·최근 시각이 같은 항목의 순서, 오래된 저장 행, 삭제된 기기와 모의 푸시 전달을 포함했다. 표시할 세션이 64개이면 이 계산의 로컬 중앙값은 공개판 7.635µs, 후보 0.711µs였다. 전체 로컬 workerd 요청은 직전 후보 대비 세션 1개에서 504→531µs, 64개에서 455→412µs였다. [세션 선별·workerd 실행 기록](verification/2026-11-26/relay-live-activity-sessions.json)

### 위젯 기록, 릴레이 쓰기와 Windows 설치 크기

위젯과 CLI는 파일에 보관된 최대 366일의 일별 기록을 동일한 Rust 함수로 검사한다. 공개 CLI가 읽던 2001년 기준시각 전후 나노초 기록을 이전 Rust CLI가 중복으로 거절하는 차이를 수정했다. Apple Silicon과 Rosetta에서 각각 257개 파일의 출력·오류를 비교했고, 독립 검사에서 아키텍처별 날짜 10,560개의 내부 비트가 Foundation과 일치했다. 366일 파일 전체 읽기의 독립 프로세스 CPU 중앙값은 Apple Silicon 635.44→604.79µs, Rosetta 1,168.65→1,152.05µs였다. [공개판·신구 위젯 아카이브 및 CLI 검증](verification/2026-11-26/widget-history-reader.json)

릴레이의 데스크톱 스냅샷 저장과 이름 변경은 같은 요청에서 읽은 기기 목록과 사용자 값을 사용해 새 콘텐츠 번호를 배정한다. 로컬 workerd에서 16대·공급자 32개의 스냅샷 저장은 직전 후보 1,104→899µs, 이름 변경은 1,725→1,044µs였다. 별도 SQLite 검사에서 네 계정의 요청 256개와 재시작 후 여섯 테이블을 공개판과 대조했다. [workerd와 독립 재생](verification/2026-11-26/relay-desktop-write-sequence.json)

Windows 설치용 CLI 호스트는 업데이터에서만 필요한 라이브러리를 패키지 기본값에서 제외했다. 같은 선택을 적용한 두 번째 성공 CI에서 공개 MSI 대비 설치 크기가 x64 4,094,204바이트, ARM64 4,176,117바이트 줄었다. 양 아키텍처에서 MSI 수명 주기 15개와 MSIX 검사 6개가 통과했다. ARM64의 독립 실행 한 건은 호스티드 러너가 GitHub와 통신을 잃어 실패했다. 기본 옵션으로 생성한 호스트는 명시적 실험 옵션으로 만든 파일과 바이트가 일치했다. 확장 JSON을 관리 호스트에 위임할 때 발생하는 실행 비용은 별도 측정에 포함했다. [설치 파일·실행 시간·실패 원문](verification/2026-11-26/windows-private-cli-default.json) · [성공한 Windows CI 작업](https://github.com/dlfkdLR/CodeRim/actions/runs/45796690019)

공식 xAI 일별 청구 응답의 Rust 처리 실험은 양 아키텍처에서 각각 1,019건이 기존 QuickJS 결과와 일치했다. 실제 요청 범위인 30일에서 전체 처리 시간은 Apple Silicon 0.862→0.856ms, Rosetta 1.965→1.946ms였다. 적은 일수에서 이득이 일관되지 않아 해당 공급자의 기존 구현을 유지했다. [합성 응답과 채택 판단](verification/2026-11-26/xai-billing-evaluation.json)

### Windows 노치 공급자 링

공개판과 `09e3fbce`를 실제 Windows WPF 창에 장착해 96·144·192 DPI에서 비교했다. x64와 ARM64 각각 576개 상태별 프레임과 접근성 라벨이 5쌍의 프로세스에서 일치했고 서로 다른 이미지는 411개였다. 그라데이션 진행률 100%의 그리기 중앙값은 x64 578.38→159.52µs, ARM64 678.63→186.93µs였다. 관리 힙 할당은 두 환경에서 약 154.3KB에서 24.7KB로 줄었다. [네이티브 렌더링, 대표 PNG 해시와 시간](verification/2026-11-30/windows-provider-ring-native.json)

### Windows 기본 설치판과 사용량 스캐너

Windows 활동 판독기는 파일 끝에서 가장 최근에 완성된 기록을 찾는다. Apple Silicon에서 실제 `ReadCodex`·`ReadClaude`의 파일 이력 130개·408개 출력과 독립 이력 84개·1,428개 출력이 공개판과 일치했다. 3만 줄이 추가된 파일을 다시 읽는 중앙값은 직전 구현 대비 Codex 41.20→4.30ms, Claude 38.69→4.88ms였다. 한 페이지 이하의 첫 파일은 관리 경로에서 처리하고 두 번째로 내용이 바뀐 파일부터 Rust를 사용한다. 첫 호출 24쌍에서 직전 구현과의 차이는 Codex +0.084ms, Claude +0.200ms였다. [파일 경계, 첫 호출, 반복 검색의 측정값](verification/2026-11-30/windows-activity-tail-local.json)

`09e3fbce`의 Windows x64·ARM64에서도 각각 130개 파일 이력, 408개 작업과 20개 오류 결과가 공개판과 일치했다. 새 내용이 3만 행인 로그의 재검색 중앙값은 x64에서 Codex 96.30→9.66ms와 Claude 81.82→10.24ms, ARM64에서 221.65→10.56ms와 202.97→11.15ms였다. 12개 새 프로세스의 첫 소형 로그에서는 네이티브 DLL 지연 로딩을 확인했다. x64 첫 호출 중앙값은 직전 구현보다 각각 0.46ms와 0.53ms 늘었다. [Windows 실행별 자료 및 설치 아키텍처](verification/2026-11-30/windows-activity-tail-native.json)

Windows 설정 차트에서 7일·30일 막대와 선의 좌표, 눈금, 높이 계산을 Rust로 옮겼다. 독립 검토로 공개판 수식과 1,180,566개 double 비트가 일치했다. `e2b2d4ac`의 x64·ARM64 MSI 설치는 두 환경 모두 통과했다. 같은 실행의 차트 검사는 공개판 App.xaml을 다른 어셈블리의 테스트 서브클래스로 열다가 실패했다. 이후 두 소스의 실제 WPF 리소스와 같은 어셈블리에 테스트 서브클래스를 넣었고, 두 Windows 대상 모두 같은 App.baml을 빌드했다. [수치 검산, Windows 실패, 리소스와 MSI 영수증](verification/2026-11-30/windows-settings-charts-first.json)

수정한 `db154594`에서 Windows x64·ARM64의 설정 차트가 모두 통과했다. 각 실행에서 공개판과 후보의 실제 WPF 60프레임, 18개 일별 버튼의 포커스·히트테스트·UI 자동화 선택, Tab 이동 후 Space를 눌러 날짜가 바뀐 6건이 일치했다. 각 아키텍처의 대표 이미지 3쌍에서 RGBA가 동일했다. 30일 모델 선 차트 리사이즈 중앙값은 x64에서 7.08→1.66ms, ARM64에서 10.43→3.15ms였고, 관리 할당량은 약 1.1MB에서 152KB로 줄었다. [네이티브 픽셀, 키 입력, 기간·모드별 비용 및 MSI](verification/2026-11-30/windows-settings-charts-native.json)

이전 `09e3fbce`의 ARM64 MSI는 설치·롤백을 마쳤다. 같은 커밋의 x64 MSI 실행은 GitHub 호스티드 러너와 서버 간 연결이 끊겼고 설치 영수증을 남기지 못했다. [GitHub 진단과 ARM64 설치 결과](verification/2026-11-30/windows-09e3-package.json)

Windows 알림 영역 메뉴의 명령 순서, 단축키, 체크·활성 상태 연결, 팝업 개폐, 아이콘 교체·종료를 Rust가 결정한다. 같은 크기·색의 아이콘은 외관 알림 때 재사용하며 네이티브 메뉴의 색은 다시 그린다. macOS arm64의 실제 .NET 호출에서 327,680개 상태 전이를 대조했다. 독립 검토는 공개판과 후보의 실제 TrayIconHost를 독립 WinForms 대역에 연결해 3,034개 표시 상태와 아이콘 생성·설치 실패 및 재시도 24건을 검증했다. [로컬 상태, 반복 실패 복구 및 독립 검토](verification/2026-11-30/windows-tray-menu-local.json)

`471689fd`의 Windows x64는 Explorer의 실제 아이콘 등록·제거, 좌우 클릭과 팝업 닫기, 다섯 키보드 명령을 확인했다. 공개판과 후보의 메뉴 네 상태와 아이콘 이미지가 모두 같았다. 같은 외관을 다시 적용하는 시간은 905.47→20.13µs였고, 단독 테스트를 새 프로세스에서 실행한 최초 생성은 91.34→95.90ms였다. ARM64에서는 공개판 아이콘의 화면 좌표를 조회할 수 없어 비교가 중단됐다. 후속 검사는 셸에 등록된 아이콘 ID와 화면 좌표를 각각 확인한다. [아키텍처별 셸 진단, 픽셀, 첫 생성 및 반복 갱신 비용](verification/2026-11-30/windows-tray-menu-first-native.json)

Windows 활동 탭의 토큰·비용 차트는 시간 간격, 버킷 사이의 선택 영역, 축 눈금과 라벨의 클리핑 폭을 Rust에서 계산한다. WPF는 현재 문화권·폰트·DPI로 말줄임표를 측정한다. 독립 검토에서 공개판과 위치·폭의 double 1,043,280개가 비트 단위로 같았고, Int64 극단값을 포함한 추가 292,008개 값도 일치했다. 좌표 계산만 측정한 macOS arm64 .NET 실행에서 1개 눈금은 FFI 고정비가 남았으며, 30개 눈금·막대는 각각 공개판보다 빠르게 계산됐다. [독립 경계값 검사와 크기별 비용](verification/2026-11-30/windows-activity-timeline-local.json)

`525f0de5` Windows CI에서 공개판과 후보 WPF 창을 아키텍처마다 다섯 쌍 띄웠다. x64와 ARM64 모두 96개의 서로 다른 프레임, 포커스·UIA 선택·Space 각 12회, 실제 Tab+Space 6회가 일치했다. 각 아키텍처에서 PNG 네 쌍을 RGBA로 다시 읽어 비교했다. 리사이즈당 할당은 12개 구성에서 모두 128~3,864바이트 줄었다. 시간 중앙값은 ARM64 12개와 x64 10개에서 줄었다. x64의 자정 토큰 차트는 108.09→109.95µs, 30일 토큰 차트는 2.673→2.722ms였다. [WPF 타임라인 프레임·입력·시간·할당](verification/2026-11-30/windows-activity-timeline-native.json)

같은 커밋에서 트레이 메뉴의 네 상태와 아이콘 PNG 한 쌍씩, 다섯 키보드 명령, 반복 갱신 시 GDI 개수를 두 아키텍처에서 대조했다. x64 Explorer는 공개판과 후보를 각각 다섯 번 등록하고 제거했다. ARM64에서는 양쪽 다섯 실행 모두 등록 중에도 GetRect가 E_FAIL을, NIM_MODIFY가 false를 반환해 셸 등록 확인이 실패했다. 같은 갱신을 반복했을 때 x64 트레이 한 회는 972.41→62.94µs, ARM64는 582.74→28.29µs였다. 새 프로세스의 첫 생성은 x64 95.57→98.79ms, ARM64 90.26→94.90ms였다. [제어별 셸 결과·메뉴 픽셀·GDI·첫 생성](verification/2026-11-30/windows-tray-menu-shell-native.json)

x64와 ARM64 MSI 작업에서 공개 v2.1.41과 후보 사이의 설치·복원·수리·제거, 실행한 CLI 출력, 설치 파일 해시를 확인했다. [두 아키텍처의 실제 패키지 영수증](verification/2026-11-30/windows-525f-package.json)

Windows 노치 목록과 대시보드 토큰 갱신이 사용하는 세션 트리를 공개 v2.1.41과 비교했다. macOS .NET 10.0.12의 arm64와 Rosetta x64에서 각각 549건의 출력 17,885행과 예외 4개가 일치했다. 별도 검토자가 ID가 겹치는 원격·로컬 부모, 손상된 순환 관계, 두 번째 열거에서 내용이 바뀌는 입력까지 포함해 620건에서 전체 필드·참조·순서를 다시 대조했다. 8개 세션 트리의 관리 힙 할당은 호출당 18,792→6,584바이트였고, 1,024단계 스트레스 입력은 31,309,576→764,784바이트였다. [두 런타임의 전체 비교와 독립 검증](verification/2026-11-27/windows-activity-groups-local.json)

Windows 대시보드의 세션 갱신 메서드를 macOS .NET에서 실행해 arm64와 Rosetta x64 각각 공개판과 1,486건의 출력 18,765행과 예외 186개가 일치함을 확인했다. 새 프로세스에서 빈 목록에 첫 세션을 표시할 때 공개판→후보 중앙값은 arm64 1.69→0.42ms, Rosetta 6.13→2.96ms였고, 세션 한 개가 이미 있는 첫 갱신은 각각 3.12→4.97ms, 11.29→16.20ms였다. 별도 검토에서 브리지 로드 전후 각각 630건과 초기 목록 105건의 이벤트 순서·재진입·배열 사본을 대조했다. [실행 조건과 전체 측정값](verification/2026-11-27/windows-activity-refresh-local.json)

같은 변경을 Windows 네이티브 x64·ARM64에서 실행해 각 1,486개 결과와 예외·알림을 공개판에서 재현했다. 1,024행의 반복 재정렬은 공개판→후보가 각각 1.957→0.119ms, 2.529→0.191ms였고 두 플랫폼 모두 관리 할당은 270,760→82,016바이트였다. 처음 한 세션을 표시하는 시간은 1.390→0.199ms, 2.315→0.314ms였지만 한 세션이 이미 있는 새 프로세스에서 갱신할 때는 2.144→2.801ms, 3.187→4.276ms였다. 양쪽에서 MSI 검사 15개와 MSIX 검사 6개가 통과했다. [네이티브 측정과 설치 검증](verification/2026-11-27/windows-activity-refresh-79c865e2.json) · [Windows CI](https://github.com/dlfkdLR/CodeRim/actions/runs/45920094076)

Windows 네이티브 x64·ARM64에서 각 1,486개 대시보드 갱신 결과가 공개판·직전판과 일치했다. 이미 열렸던 트리에서 한 세션이 완료될 때 처음 세 번 갱신의 공개판→직전→후보 중앙값은 x64 2.905→5.854→2.166ms, ARM64 3.194→6.461→2.273ms였다. 콜드 상태의 지속 표시에서는 각각 2.469→3.289→2.475ms와 2.790→3.923→3.037ms였다. 8·64행에서 공개판보다 느린 최초 갱신이 남았다. 두 아키텍처에서 MSI 15단계·MSIX 6단계·공개 설치본 업그레이드 및 복구 6단계가 통과했다. x64 첫 설치 작업은 호스팅 러너의 연결이 끊겼고, 같은 SHA의 해당 작업만 다시 실행해 설치·롤백·제거를 확인했다. [로컬 검증](verification/2026-11-27/windows-single-activity-local.json) · [네이티브 12조건과 설치 작업 결과](verification/2026-11-27/windows-single-activity-3bc3e990.json) · [Windows CI](https://github.com/dlfkdLR/CodeRim/actions/runs/45923059589)

`e6af546`의 Windows x64·ARM64에서 MSI 수명 주기 15개와 MSIX 검사 6개가 각각 통과했다. 공개 v2.1.41 MSI로 설치한 파일 대비 후보 설치 크기는 x64 4,087,266바이트, ARM64 4,169,693바이트 줄었다. 확장 필드가 있는 스냅샷을 설치된 CLI로 읽는 시간은 일곱 번의 새 프로세스 중앙값으로 x64 217.50→10.81ms, ARM64 189.55→14.33ms였다. 시간대가 없는 날짜는 기존 관리 호스트를 호출해 동일한 결과를 반환하며 x64 213.32→225.10ms, ARM64 186.08→213.96ms였다. 각 환경에서 합성 로그의 Claude 세션 20개 조건과 Codex 첨부 37개 조건을 비교했다. 65,536개 이벤트를 16,384개 세션으로 묶는 시간은 x64 26.51→3.47ms, ARM64 27.02→3.93ms였다. [설치·스캐너 영수증](verification/2026-11-26/windows-install-scanner-e6af546.json) · [Windows CI 실행](https://github.com/dlfkdLR/CodeRim/actions/runs/45801672728)

Apple Silicon의 .NET 10에서 `615dce6`의 두 소스 지문을 확인해 다시 빌드했다. 합성 Codex 입력 1,154개를 여덟 가지 조건에서 읽은 결과와 UTF-16 코드 단위 65,536개의 반환값·예외가 공개판과 일치했다. 직전 후보 대비 순번이 있는 이미지 8개의 관리 힙 할당은 한 줄당 1,974→1,294바이트, 순번이 없는 이미지 64개는 113,782→112,582바이트였다. [고정 커밋의 독립 입력·측정](verification/2026-11-26/windows-codex-input-615dce6.json)

Windows x64·ARM64에서 공개판과 후보가 합성 스트림 495개의 반환 줄 24,638개와 예외 53개, 실제 스캐너의 이벤트 3,072개에서 일치했다. 접두 해시를 계산하며 3,072줄을 읽는 시간은 x64 3.11→0.57ms, ARM64 3.58→0.69ms였다. 전체 스캔은 각각 20.54→7.55ms, 28.67→11.79ms였다. .NET 계층형 컴파일을 끈 새 프로세스에서 65,537바이트를 처음 읽을 때는 x64 3.96→10.66ms, ARM64 4.68→12.12ms였다. 독립 검토자는 Apple Silicon에서 별도로 구성한 스트림 380개의 보관된 반환 줄 110,444개와 취소·오류를 비교했다. 선행 Claude 파서가 32KiB 입력에서 보인 Windows x64 회귀도 영수증에 기록했다. [스트림·Claude 파서 실측](verification/2026-11-26/windows-bounded-stream-d4aa6f6.json) · [네이티브 Windows CI](https://github.com/dlfkdLR/CodeRim/actions/runs/45809042483)

후속 b7393845의 Windows x64에서 큰 Claude 사용자 레코드(32KiB)를 무시하는 시간은 공개판 3.56µs, 후보 3.58µs였다. 동일한 크기의 Windows 경로 레코드는 9.87→8.42µs였다. 새 프로세스에서 65,537바이트를 처음 읽는 시간은 기본 .NET JIT에서 9.22→7.50ms, 계층형 컴파일을 끄면 5.12→13.53ms였다. ARM64의 첫 시도는 스냅샷 파일 교체의 공유 위반으로 후속 비교가 생략됐다. 같은 커밋의 ARM64 작업만 다시 실행한 결과, 864개 Claude 파싱 결과와 495개 스트림 비교가 통과했다. 2,048개 이벤트 스캔은 39.41→17.34ms였고, 65,537바이트 첫 읽기는 기본 JIT에서 8.38→7.81ms, 계층형 컴파일을 끄면 4.82→12.52ms였다. [두 아키텍처의 실제 결과와 첫 실패 기록](verification/2026-11-26/windows-stream-followup-b7393845.json)

`7cd85986`의 Windows x64·ARM64에서 공유 위반을 재현하는 스테이징 파일 검사를 포함해 Core 테스트가 각각 4,658개 통과했다. 공개 v2.1.41과 Claude 파싱 886개, 스트림 495개가 일치했다. 3,072개 이벤트를 읽는 시간은 x64 18.80→6.98ms, ARM64 27.98→11.93ms였다. 65,537바이트를 새 프로세스에서 처음 읽는 시간은 기본 JIT에서 각각 6.65→2.67ms, 7.67→3.44ms였고 계층형 컴파일을 끄면 각각 3.52→4.27ms, 4.20→4.48ms였다. 두 플랫폼 모두 MSI 검사 15개와 MSIX 검사 6개를 통과했고 공개 MSI 대비 설치 크기는 각각 4,038,721바이트, 4,130,878바이트 줄었다. [측정값과 설치·롤백 내역](verification/2026-11-27/windows-native-7cd85986.json) · [Windows CI](https://github.com/dlfkdLR/CodeRim/actions/runs/45912414828)

### macOS 업그레이드 복구, 노치 재열기와 수집기 장시간 실행

Rust가 SQLite 스키마 0→18의 단계별 커밋과 실패 시 롤백을 처리한다. Apple Silicon과 Rosetta에서 각각 19개 과거 버전을 준비해 공개판·Swift·Rust 세 가지 구현의 데이터와 오류를 비교했다. 독립 검토에서는 아키텍처별 37개 지점 중 35곳에서 양 구현의 프로세스를 실제로 강제 종료했다. 공개판→후보와 후보→공개판으로 파일을 다시 열었을 때 스키마, 모든 테이블의 내용과 무결성 검사가 같았다. 최신 버전 파일을 처음 확인하는 시간은 Apple Silicon 7.96→8.96µs, Rosetta 11.25→13.67µs였다. [단계별 업그레이드·복구·측정 결과](verification/2026-11-26/macos-sqlite-schema-upgrade.json)

데이터 설정에서 처음·마지막 이벤트 시각을 읽을 때 정상 DB는 인덱스 양 끝을 찾고, 두 시간 인덱스가 빠진 복원본은 한 번 순회한다. 65,536행을 넣고 외부 커밋으로 캐시를 무효화한 전체 호출의 CPU 중앙값은 Apple Silicon 2,099→84µs, Rosetta 3,647→63µs였다. 인덱스가 모두 없는 Apple Silicon 복원본에서는 CPU 3,147→3,082µs, 경과 시간 3,554→4,442µs였다. 메모리가 부족한 조건에서는 더 큰 쿼리가 미커밋 트랜잭션을 되돌릴 수 있어, 이미 열린 트랜잭션에는 기존 짧은 집계문을 사용한다. 아키텍처별 메모리 한도 162개씩을 자동 커밋과 쓰기 트랜잭션에서 각각 적용해 결과·오류·트랜잭션 상태를 대조했다. [전체 설정 조회·복원본·메모리 제한 결과](verification/2026-11-26/macos-statistics-restore-and-limits.json)

노치 창의 고정, 열기, 접기 예약과 취소는 창마다 따로 처리한다. 공개판에서 포인터가 떠난 뒤 접힘 예약 중 컨트롤러를 닫았다 다시 열면 계속 펼쳐지는 오류를 재현했고, 후보는 다음 예약에 접혔다. 각 아키텍처에서 120,000개의 독립 상태 전이를 대조했다. 잠긴 콘솔에서 안정화된 AppKit 캡처 10쌍과 SwiftUI 캡처 5쌍은 픽셀이 일치했다. 전환 직후 5쌍 중 3쌍에는 차이가 있었고, 기존 애니메이션 XCTest 2개는 양쪽 모두 실패했다. [동작 차이와 AppKit 캡처·검사 원자료](verification/2026-11-26/macos-notch-interaction.json)

로그인한 Apple Silicon Mac에서 공개판과 `f440a9d0`의 실제 노치 창에 같은 합성 포인터·메뉴 이벤트를 주고, SwiftUI의 렌더링 시계를 같은 간격으로 진행시켰다. 5개 상태에서 17프레임씩 두 번 캡처해 전체 650×840 RGBA 픽셀을 비교했다. 열림·고정·접힘은 각각 15·13·13개의 서로 다른 모습을 그렸고, 두 버전의 중간 프레임까지 일치했다. 독립 실행을 포함한 6세트(510개 PNG)는 모든 15개 조합에서 파일 바이트가 같았다. 앞서 잠긴 콘솔에서 실패한 가장자리 도착·페이드도 이번에는 양쪽 모두 7개 테스트를 통과했다. 이 비교는 고정된 렌더링 시점의 창 콘텐츠를 다루며, 실제 디스플레이의 프레임 간격과 물리 Intel의 애니메이션은 미검증이다. [샘플 시점·대조군과 검증 명령](verification/2026-11-27/macos-notch-animation.json)

실제 시간으로 재생한 노치는 ScreenCaptureKit에서 테스트 프로세스의 노치 창 하나만 관찰했다. 최초 4회 중 후보 1회의 창 캡처 높이는 836픽셀, 다른 3회는 840픽셀이었다. 창 매핑을 기다린 별도 4회는 AppKit·WindowServer·캡처 필터에서 모두 325×420pt(@2x)였다. 이때 표시된 320프레임에서 시작·고정 해제 직전·마지막 접힘의 전체 픽셀은 네 실행이 일치했다. 고정 직전에는 공개판끼리도 차이가 있었다. 전환 시작으로부터 같은 벽시계 간격에 관측한 중간 프레임도 같은 버전을 다시 실행했을 때 달랐다. 실제 시간의 모든 프레임에 대한 동등성과 물리 패널 출력은 미확정이다. [창 크기·상태별 해시와 시간대별 비교](verification/2026-11-27/macos-notch-windowserver.json)

공개판과 f50fd5c 설치본을 독립된 프로필로 같은 Mac에서 30분간 실행했다. 30초마다 합성 세션에 추가한 61건의 토큰 증분, 누적치 239, 파일 끝 체크포인트와 SQLite 무결성이 모두 일치했다. 종료 시점의 프로세스 누적 CPU는 12.00→4.31초, 피크 메모리 풋프린트는 24,151,120→23,282,552바이트였다. 논리 쓰기는 4,972,556→5,210,124바이트였다. 이 실행에서는 실제 배터리 방전량을 측정하지 않았다. [61개 샘플과 프로세스 카운터](verification/2026-11-26/macos-collection-soak-f50fd5c.json)

d7f5808의 같은 제품 소스 집계에서 110,012줄 중 Rust는 14,618줄(13.288%)이다. Swift 46,435줄, C# 44,017줄에 네이티브 UI와 이관 대상 로직이 남아 있다. [언어별 소스 집계](verification/2026-11-26/production-source-lines.json)

### 사용량 품질과 통합 설치본

최근 사용량과 전체 이력의 완전성을 함께 판단할 때 정상 세션 카운터를 한 번 읽는다. 복원 DB에 뷰·계산 열·같은 이름의 임시 테이블이 있으면 기존 SQL의 오류 순서를 보존한다. Apple Silicon과 Rosetta 각각에서 실제 조회 1,150건이 직전 후보와 일치했다. 공개판과 다른 32건은 기존에 수정한 음수 카운터의 품질 표시였다. 6개 과거 버전의 DB를 업그레이드해 다시 읽은 스냅샷 216개와, 별도 프로세스가 쓰는 동안 읽은 스냅샷 9,480개를 확인했다. 정상 카운터 65,536개에서 캐시를 무효화한 조회의 CPU 중앙값은 공개판·직전 후보·최종 후보 순으로 Apple Silicon 2,454/4,811/2,445µs, Rosetta 3,963/7,512/3,834µs였다. [오류 순서·동시 쓰기·버전별 성능](verification/2026-11-26/macos-snapshot-quality.json)

d7f5808의 Universal 2 로컬 설치본은 ZIP 25,871,938바이트, DMG 29,255,294바이트였다. 각 패키지를 임시 디렉터리에 설치해 CLI 프로세스 검사 116개를 통과했고, 같은 실행 파일로 공개판→후보→공개판 순서의 데이터 재열기와 백업 복원을 확인했다. 9쌍의 첫 노치 표시 중앙값은 새 프로필 196.46→179.80ms, 같은 프로필 재열기 184.93→181.29ms였다. 운영체제 파일 캐시를 비우지 않은 프로세스 시작 측정이다. 이 커밋에서 Rust 테스트 71개와 SQLite·설정 동작 XCTest 36개가 통과했다. [설치 파일·복구·첫 창 측정](verification/2026-11-26/macos-installed-d7f5808.json)


같은 d7f5808 설치본을 빈 프로필에서 30초 예열하고 90초씩 세 쌍으로 측정했다. 주 프로세스의 유휴 CPU 중앙값은 공개판 0.485%, 후보 0.195%였고, 메모리 점유량은 23,577,488→22,577,968바이트였다. 디스크 읽기 중앙값은 1,732,608→2,646,016바이트, 패키지 유휴 깨우기는 30→34회였으며 표본 편차가 있었다. 전원 어댑터에 연결한 상태여서 배터리 방전량은 측정하지 않았다. [프로세스별 원자료](verification/2026-11-26/macos-installed-d7f5808.json)

### 노치의 사용량 저장과 세션 완료 알림

공급자 응답이 도착하면 바뀐 항목만 다시 인코딩한다. Apple Silicon에서 합성 공급자 70개의 전체 새로고침 CPU 중앙값은 공개판 35.23ms, 후보 5.29ms였다. 같은 최적화를 적용한 Swift 저장기와 별도로 비교한 결과는 5.30→5.08ms였다. Rosetta에서는 공개판 64.14→후보 8.26ms였다. 저장된 원본 바이트와 쓰기 횟수, 계정 소유자 복원을 두 아키텍처에서 확인했다. 공개판과 후보를 다섯 번 시작하는 네 가지 전환 순서가 각각 965개 관측에서 일치했다. [공급자별 저장·복원 및 성능 검증](verification/2026-11-26/macos-notch-reading-archive.json)

완료 알림은 직전 상태가 작업 중이었던 세션을 추적한다. 각 아키텍처에서 11,000개 입력을 독립 비교한 결과 7,195개 완료·대기 이벤트의 내용과 순서가 일치했다. 설정 54개 조합에서 실제 컨트롤러 콜백 1,080회를 실행해 소리 요청 168회, 5초 노치 표시 요청 216회의 대상을 대조했다. 소리와 창은 기록용 대역으로 관찰했다. Apple Silicon의 세션 16개 혼합 상태에서 조회 CPU 중앙값은 3.14→2.26µs였다. 작업 중인 세션 한 개만 거듭 읽을 때는 0.167→0.225µs로 늘었다. [완료 이벤트·알림 설정·성능 검증](verification/2026-11-26/macos-notch-session-completion.json)


### 설정에서 통계 재구축 및 이력 삭제

통계 재구축과 로컬 이력 삭제를 하나의 SQLite 트랜잭션에서 처리한다. Apple Silicon과 Rosetta에서 각각 67개의 성공·오류·재시도·다시 열기 시나리오를 공개판과 비교했다. 16,000행인 DB에서 커밋 전 강제 종료 6회는 기존 데이터를 복구했고, 커밋 후 강제 종료 6회는 삭제 결과와 재수집 제외 목록을 복구했다. 두 프로세스의 동시 요청 6회와 오류 뒤 재시도 30회도 공개판과 일치했다. 전체 처리 시간은 DB 크기와 작업 종류에 따라 증감했다. [설정·무결성·장애 복구 검증](verification/2026-11-26/macos-history-maintenance.json)

### macOS 세션 조회와 알림

공개판과 후보에서 동일한 Claude 세션 파일을 반복 조회했다. 두 아키텍처에서 전체 모니터 상태 63개가 일치했고, 별도 입력 65개에서도 같은 세션을 반환했다. Apple Silicon의 CPU 중앙값은 유휴 세션 1개에서 222→98µs, 활성 세션 8개에서 1.55→0.53ms였다. 파일이 없는 세션 8개는 약 0.53ms였다. 시간과 크기가 같은 파일에 대해서만 이전 활동 판정을 재사용한다. [모니터 상태·측정값](verification/2026-11-27/macos-claude-monitor.json)

사용량 수집기는 같은 SQLite 연결에서 세션별 누적 카운터 조회문을 재사용한다. Apple Silicon과 Rosetta에서 아키텍처별로 1,257회 읽어 행 값과 타입, 읽기·바인딩·준비 오류 단계와 문구를 매번 새로 준비한 쿼리와 비교했다. WAL 쓰기 중 기존 읽기 트랜잭션이 보는 값과 재개방 결과도 일치했다. 공개판 대비 단일 조회의 왕복 시간 중앙값은 Apple Silicon에서 20.32→7.82µs, Rosetta에서 38.27→9.97µs였다. 전체 수집기의 연속 증분 갱신은 아키텍처별로 결과가 달라 성능 판정을 보류한다. [SQLite 비교와 수집기 실측](verification/2026-11-27/macos-session-counter.json)

세션 완료 알림은 바쁜 세션의 ID가 단 하나이고 48바이트 이하일 때 그 값을 Rust 상태에 직접 저장한다. 48바이트 경계와 긴 ID를 포함해 아키텍처별 완료·소리 선택 상태 2,344개를 공개판과 대조했다. Rosetta에서 바쁜 세션 하나를 계속 조회할 때 CPU 중앙값은 공개판·직전·후보 순으로 579·560·497ns였고, 매번 다른 세션이 바쁠 때는 511·537·444ns였다. [상태 추적·독립 ABI 검사](verification/2026-11-27/macos-session-completion-inline.json)

### Relay 기기 재페어링과 저장 이력 보존

복원한 기기 JSON의 ID 또는 세션과 SQLite 페어링 행의 값이 충돌하면 해당 데스크톱은 HTTP 401과 `pairing_required`를 받는다. 기존 기기 행과 사용량을 보존하면서 새 연결을 허용한다. 합성 DB 52개 시나리오 중 48개에서 공개판의 응답과 저장 결과가 일치했다. 4개는 사용자가 승인한 ID 충돌 처리 기준을 통과했다. 실제 로컬 Worker에서 공개판 저장소를 열어 스냅샷 업로드·이름 변경·연결 해제를 거부하는지, 새 페어링으로 다시 데이터를 보내는지, 구버전으로 돌아가도 기존 행이 보존되는지 확인했다. 16대 한도에서도 기존 행을 남기고 대체 기기를 연결할 수 있었다. [오류·재페어링·롤백 검증](verification/2026-11-27/relay-restored-device-report.json)

같은 Worker에서 16대가 연결된 계정의 변경 없는 보고는 요청당 SQLite 읽기가 33→3행(저장된 사용자 설정이 있으면 34→4행)이었고 쓰기는 0행이었다. 노드 기반 전체 경로 비교에서 1대·제공자 2개의 변경 없는 보고는 공개판 96.5µs와 후보 96.7µs였고, 8대·제공자 70개의 변경 보고는 1,789.6→738.7µs였다. 같은 테스트에서 단일 기기의 일부 변경 보고는 더 오래 걸렸다. 공식 하네스는 추가한 회귀 테스트를 검증 입력 변경으로 분류해 이 변경을 `REJECT`로 기록했다. 직접 실행한 테스트와 별개로 이 판정을 유지한다. [시나리오별 CPU·SQL 결과](verification/2026-11-27/relay-restored-device-report.json)

`b7393845`의 로컬 ZIP·DMG에서는 같은 Universal 2 앱 실행 파일을 확인했다. 설치 파일은 각각 25,904,454바이트와 29,296,858바이트였다. 서명은 로컬 ad-hoc이다. [설치 파일·실행 파일 해시](verification/2026-11-27/macos-b7393845-local-install.json)

`555e2e2c`의 제품 소스 111,245줄 중 Rust는 15,370줄(13.816%)이다. 카운트는 주석과 공백을 포함하고, 기능 완료율은 별도로 평가한다. [언어별 범위와 집계](verification/2026-11-26/production-source-lines.json)

### macOS 활동 스캔, SQLite 쓰기 및 앱 롤백

Codex 활동 스캐너가 10,080행을 처음 읽을 때 Apple Silicon의 CPU 중앙값은 공개판 65.57ms, 직전 후보 17.95ms, 새 후보 11.80ms였다. 공개판·직전·후보에 별도로 생성한 2,940개 레코드를 차례로 넣어 각 행을 읽은 직후의 결과도 비교했다. Apple Silicon과 Rosetta에서 각각 1,839개의 서로 다른 상태가 일치했다. 이미 캐시된 스캔과 극단적으로 조밀한 입력에서는 결과가 일정하지 않았다. [실제 스캐너 결과 및 독립 비교](verification/2026-11-27/macos-codex-activity-scanner.json)

SQLite에 체크포인트를 쓸 때 Swift 문자열의 UTF-8 바이트를 빌려 Rust에서 검증하고 SQLite가 복사하도록 했다. 양쪽 아키텍처에서 각각 별도 C ABI 단언 12,987개와 실제 공개판·직전·후보 간 쓰기·읽기 9개 조합을 검증했다. 긴 유니코드 경로를 포함한 실제 커밋의 CPU 중앙값은 공개판→후보가 Apple Silicon 1,530→284µs, Rosetta 1,868→330µs였다. 짧은 값의 전체 트랜잭션 시간에는 일관된 개선이 없었다. 두 변경 모두 직접 검사를 통과했고, 범용 하네스의 공식 판정은 `INCONCLUSIVE`다. [SQLite 무결성·롤백 및 소요 시간](verification/2026-11-27/macos-sqlite-text-writes.json)

`555e2e2c`의 ZIP(25,911,181바이트)과 DMG(29,301,852바이트)를 각각 임시 경로에 설치했다. 앱·위젯·재시작 도우미의 양쪽 CPU 슬라이스와 서명을 검증했다. 동일한 schema 18을 읽는 공개판→후보→공개판에서 누적 토큰은 100→125→133이었고, 백업 복원 후 다시 수집해도 133이었다. 이 설치 파일은 로컬 ad-hoc 서명을 사용했다. [설치 및 복구 결과](verification/2026-11-27/macos-555e2e2c-local-install.json)

### 실제 배터리 전원 비교

Apple M5 Mac에서 충전기를 분리한 상태로 공개판 v2.1.41과 후보 `555e2e2c`를 네 쌍으로 번갈아 실행하고, 앱을 실행하지 않은 대조 구간도 앞뒤에 두었다. 각 72초 구간에 같은 합성 사용량 변경 3개를 넣었다. 앱을 실행한 여덟 구간 모두 화면 잠금이 풀려 있었고, 결과는 schema 18, 이벤트 4개, 누적 17토큰으로 같았다. 앱 프로세스의 에너지 중앙값은 0.539→0.181J, CPU 시간은 844.7→424.6ms였다. 인터럽트에 의한 깨우기 중앙값은 462.5→508.5회였다. [구간별 수치와 70개 관측값](verification/2026-11-27/macos-on-battery-555e2e2c.json)

배터리의 원시 잔량 감소를 각 구간의 최대 용량 대비 백분율로 환산한 중앙값은 공개판 0.779%, 후보 0.443%, 앱 없는 대조 구간 0.878%였다. 네 쌍 모두 후보 쪽 감소량이 작았지만 시스템 전체 부하가 달랐고 공개판 첫 구간에 컴파일도 관측됐다. 이 결과만으로 앱이 절약한 배터리 비율이나 사용 시간 연장을 확정할 수 없다.

### iOS Live Activity 푸시 등록

CodeRim이 ActivityKit으로부터 받은 바이트를 한 개의 UTF-8 버퍼에서 소문자 16진수로 바꿔 기존 두 등록 요청에 전달한다. 합성 입력 0~4,096바이트로 시작 토큰과 개별 Activity 토큰 양쪽을 확인했다. 공개판·Swift 호환 빌드·Rust 빌드의 전송 본문과 재시도·취소 이력 738개가 아키텍처별로 일치했다. 같은 Rust 재시도 로직을 쓰는 직전 후보와 비교한 등록 시간 중앙값은 Apple Silicon 43.27→21.92µs, Rosetta 78.67→31.45µs였다. 표준 미서명 arm64 iPhone Release 앱에서 인코더 심볼을 확인했다. 실제 iPhone의 APNs 전송은 미검증이다. [C ABI 경계·기기용 바이너리·등록 비교](verification/2026-11-27/ios-push-token-wire.json)

### Claude 도구·스킬 차트 및 Windows 세션 트리

실제 Claude 활동 스캐너에서 유효한 도구 블록만 임시 저장한다. 마지막 요소가 잘못된 배열은 앞쪽 도구도 집계하지 않는 공개판 동작을 유지한다. Apple Silicon에서 빈 객체 22만 개와 도구 하나를 포함한 레코드의 프로세스 최대 메모리 사용량은 공개판 9.72MB, 최초 Rust 구현 22.00MB, 수정 후보 4.90MB였다. CPU 시간은 각각 60.87ms, 8.99ms, 5.49ms였다. 일반 도구 기록 3,000행에서 공개판은 41.89ms, 수정 후보는 8.97ms였다. 양쪽 아키텍처에서 별도의 입력 1,692개가 만든 상태 1,551개도 비교했다. [스캐너 CPU·메모리 및 독립 상태 재생](verification/2026-11-27/macos-claude-activity-scanner.json)

Windows x64와 ARM64 네이티브 CI에서 각각 WPF 세션 트리 549건·17,885행·예외 4건의 결과가 공개판과 일치했다. 1,024단계 부모 체인의 웜 처리 중앙값은 x64에서 29.14→0.92ms, ARM64에서 28.26→1.53ms였다. 두 환경 모두 관리 힙 할당이 호출당 31,309,576→764,784바이트였다. `517432be`의 CI 10개 작업 중 9개가 통과했고, Intel macOS 작업은 위젯 빌드 도중 20분 실행 제한에 도달했다. [네이티브 Windows 결과와 각 CI 작업](verification/2026-11-27/windows-activity-groups-native.json)

### 일반 설정과 활동 차트

일반 설정의 여덟 가지 갱신 모드에서 Rust가 폴링 시점과 대기 중인 분석 요청의 처리 여부를 결정한다. 첫 후보에서 주 시작일을 바꿨을 때 기존 SQLite 사용량이 117에서 0으로 보이는 회귀를 발견해 설정 읽기 순서를 복원했다. 수정 후 실제 UsageStore 테스트 8개와 Apple Silicon·Rosetta 각각의 갱신 이력 3,618건이 통과했다. 별도의 파일 감시·SQLite 시험에서도 수동 모드의 파일 변경, 타이머, 재진입을 포함한 여덟 시점의 결과가 공개판과 같았다. [설정·저장소 검증 결과](verification/2026-11-27/macos-general-usage-refresh.json)

Codex와 Claude의 일별 차트를 갱신할 때 Swift가 일별 도구 사전을 중간 복사하던 경로를 줄였다. Apple Silicon에서 서로 다른 도구 4,096개를 처음 집계한 CPU 시간은 직전 후보와 비교해 Claude 40.85→16.07ms, Codex 92.82→8.78ms였다. 두 아키텍처에서 각각 값 복사본 9개에 변경 435회를 적용한 독립 시험의 모든 상태가 공개판 및 직전 후보와 일치했다. [도구 종류별 측정·독립 상태 비교](verification/2026-11-27/macos-day-activity.json)

설정 창의 기기 이름이 한 차례 비어 있던 현상은 원인을 확정하지 못했다. 입력과 모델 변경을 관찰한 후속 시험에서는 공개판·후보 모두 14단계의 접근성 노드 805개가 일치했고 새 프로세스에서도 이름이 보존됐다. 같은 합성 환경에서 외부의 설정 파일 쓰기는 편집기 내용을 유지했고, 대상 창에 Delete 입력을 보내면 편집기·모델·저장값이 함께 바뀌었다. 최초 실패 때는 이 관찰기가 없었다. [실패 구간과 대조 시험](verification/2026-11-27/macos-settings-keyboard-journey.json)

같은 배터리 시험을 62초 예열 후 두 쌍 더 실행했다. 72초 동안 인터럽트 깨우기는 실행 순서대로 후보 1,562회, 공개판 634회, 공개판 853회, 후보 522회였다. 네 구간 모두 화면 잠금이 풀려 있었고, 동일한 사용량이 저장됐으며 컴파일러 활동도 관측됐다. 예열을 늘려도 변화 방향이 쌍마다 달라 원인과 회귀 여부를 확정하기 어렵다. [구간별 깨우기·CPU·에너지](verification/2026-11-27/macos-on-battery-555e2e2c.json)

`41557477` 기준 제품 소스는 112,752줄이며 Rust는 16,392줄(14.538%)이다. 주석, 빈 줄 및 Rust 소스 내부 테스트가 포함된다. [제품 언어별 집계와 이전 커밋](verification/2026-11-26/production-source-lines.json)

### Claude 사용량 이력과 iPhone Live Activity 연결

Claude 사용량 수집기는 같은 세션·하위 에이전트가 이어질 때 직전에 계산한 식별자를 재사용한다. 데이터베이스에 기록하는 메시지와 세션 키는 공개판과 같은 SHA-256이다. Apple Silicon에서 같은 세션의 4,096행을 처음 읽어 SQLite에 쓰는 CPU 중앙값은 공개판 891.78ms, 직전 후보 137.53ms, 새 후보 97.55ms였다. 1행은 각각 4.08ms, 3.26ms, 3.24ms였다. Rosetta에서 4,096행은 1,405.55→175.07→140.30ms였고, 한 행에서는 직전 후보 7.16ms, 새 후보 7.60ms였다. 독립 DB에서 메시지 120개와 제외 기록 15개를 확인했고, 복사된 입력 135개를 구버전으로 다시 열었을 때도 중복 집계가 없었다. [실제 수집기·SQLite·구버전 재개방 비교](verification/2026-11-27/macos-claude-import-identity.json)

iPhone 앱은 Live Activity 목록을 구독하거나 다시 시작할 때 현재 로그인에 대응하는 연결 ID를 처음 한 번 계산하고, 자격 정보가 바뀌면 폐기한다. Apple Silicon에서 활동 8개를 반복 관찰하는 중앙값은 직전 후보 6.85µs에서 0.63µs로 줄었다. 활동이 없는 합성 로그인에서는 각각 1.00µs와 1.15µs였다. 활동 선택·계정 전환 625건이 Apple Silicon과 Rosetta에서 공개판과 일치했다. 독립 검토자는 iOS 시뮬레이터와 macOS에서 각각 441건을 확인했다. 기기용 arm64 앱은 미서명으로 빌드했으며, 실제 APNs 전송은 검증 대기 중이다. [측정값과 시뮬레이터 검증](verification/2026-11-27/ios-activity-connection-cache.json)

Codex와 Claude가 프로젝트를 기록할 때 작업 경로를 매번 표준화하고, 그 결과로 화면 이름과 데이터베이스 식별자를 계산한다. Apple Silicon에서 Claude 로그 4,096행을 새로 읽는 CPU 중앙값은 단일 프로젝트에서 141.57→125.31ms, 여러 프로젝트에서 216.99→187.19ms였다. 공개판과 비교한 저장 식별자 3,806개가 Apple Silicon과 Rosetta에서 각각 일치했다. 독립 시험에서 심볼릭 링크 교체·디렉터리 생성·삭제와 긴 키의 대체 경로를 확인했고, Codex와 Claude의 SQLite 백업을 공개판으로 복원해 이력을 대조했다. [프로젝트 경로·복원·빌드별 측정](verification/2026-11-27/macos-project-identity.json)

Windows CLI는 CodeRim 스냅샷 안의 계정 표시 정보를 Rust에서 검사한다. 표시 이름·출처는 여섯 가지 명령·형식 조합의 출력에서 모두 생략된다. Apple Silicon에서 공개판과 비교한 96건 및 독립 입력 83건의 종료 코드·표준 출력·오류 출력이 일치했다. 두 번째 측정에서 유효한 계정 정보가 든 파일을 새 프로세스로 출력하는 중앙값은 55.94→2.71ms였다. 알 수 없는 필드·잘못된 값은 기존 판독기를 사용한다. [합성 입력·측정 방법·독립 검토](verification/2026-11-27/windows-cli-account-display.json)

### Windows 업데이트 목록과 설치 자산 선택

시작 시 사용량 모듈이 아직 열리지 않았으면 업데이트 조회만으로 관리 어셈블리나 Rust 브리지를 로드하지 않는다. 사용량 모듈이 활성인 Windows 앱은 현재 아키텍처의 ZIP·MSI를 Rust에서 찾고, 기존 검증기로 URL·크기·해시를 확인한다. 독립 검토에서 공개판과 후보 등 4개 빌드의 합성 응답 971개를 세 가지 로드 상태에서 비교했다. 상태별 오류 558개의 유형·메시지와 조회 순서가 일치했다. Apple Silicon에서 활성 상태의 첫 조회는 릴리스 1개 기준 6.02→4.90ms, 29개 기준 6.09→4.90ms였다. 미로드 첫 조회의 쌍별 시간 차이는 각각 +0.103ms와 +0.066ms였다. [로컬 비교·로딩 상태·검증 범위](verification/2026-11-27/windows-release-selection-local.json)

### Windows 알림 영역의 독립 아이콘

`070bc7cd`의 x64에서 같은 세션의 Explorer가 공개판·후보의 실제 아이콘과 별도 Win32 아이콘을 모두 받아들였다. 두 버전 각각 다섯 번 등록·수정·제거했다. Windows 11 ARM64에서는 세션 2에서 Explorer의 셸·작업 표시줄과 테스트 프로세스를 확인했지만, 공개판·후보의 독립 아이콘 등록도 열 번 모두 거절됐다. 두 버전의 실제 메뉴 명령, 다섯 쌍의 메뉴·아이콘 픽셀은 일치했다. ARM64 작업은 Explorer 등록 검사에서 실패했다. [양쪽 아키텍처·셸 환경과 시도별 결과](verification/2026-11-30/windows-070bc-shell-control.json)

### Windows 최초 트레이 명령 구성 비용

트레이가 요구하는 일곱 명령을 Rust의 정적 배열에서 한 번에 읽고, WinForms에는 준비된 항목을 한 번에 추가한다. `27b6fd6e`의 macOS arm64 .NET 호스트에서 정책 호출만 새 프로세스 15쌍으로 측정했다. 직전→후보 순으로 첫 명령표 요청은 브리지 미로드 시 3.737→3.481ms, 사용량 집계 직후 1.408→1.203ms였다. 두 조건 모두 managed 할당이 456바이트 줄었다. 최초 아이콘에 대한 상태 전이는 각각 191.8→135.6µs와 173.2→106.2µs였다. 독립 ASan C 검토는 8스레드에서 32,768회, 229,376행의 명령 값과 영속 포인터를 대조했다. 이 측정 범위는 명령표와 상태 전이다. [새 프로세스별 표본·독립 ABI·검증 범위](verification/2026-11-30/windows-tray-command-table-local.json)

`3f9f6990`에서 Windows 네이티브 알림 아이콘을 실제로 생성하고 첫 WinForms 팝업이 그려지는 시점까지 측정했다. 아키텍처별 신규 프로세스 60개에서 공개판·직전·후보를 순서를 바꾸며 실행했다. 첫 Paint까지의 중앙값은 공개판→직전→후보 순으로 x64 미로드 159.16→161.72→160.55ms, 이력 집계 뒤 158.72→162.50→162.24ms였다. ARM64는 각각 123.07→122.51→120.33ms와 127.33→115.01→121.92ms였다. Rust 명령표 자체의 최초 요청은 직전보다 네 가지 조건 모두 빨랐다. 같은 실행의 독립 Win32 최상위 창은 x64에서 모든 등록에 성공했다. ARM64에서는 이 창이 전경에 올라오지 않았고 공개판·후보 각 다섯 번 모두 WWAHost가 전경을 소유했다. 별도 아이콘 등록과 앱 아이콘 등록이 모두 거절돼 ARM64 소스 작업은 실패했다.

같은 커밋에서 x64·ARM64의 공개판/후보 스캐너는 정상 디스크 스캔 21단계와 수정 16,384건, SQLite 상호 복원 결과가 각각 일치했다. 스냅샷의 파일 핸들 점유 시험은 아키텍처당 100가지였다. 실제로 같은 핸들을 유지할 수 있던 76가지 모두 기존 경로 기반 이름 변경과 시험용 핸들 기반 변경이 같은 결과였고, 나머지 24가지는 점유 자체가 거절됐다. 앞서 실패한 파일 저장 테스트는 양쪽에서 새 프로세스 12회씩 통과했다. 그 실행의 일시적 공유 위반을 일으킨 프로세스는 확인하지 못했다. [네이티브 최초 페인트·점유별 결과·스캐너·Explorer의 실제 상태](verification/2026-11-30/windows-3f9f-tray-scan-publication.json)

### Windows 사용량 이력을 집계한 뒤의 첫 트레이

`d7b510e7`의 새 프로세스에서 사용량을 먼저 집계한 뒤 최초 트레이 생성 비용을 다섯 쌍 측정했다. x64 공개판→후보 중앙값은 92.73→96.12ms였고 후보가 다섯 쌍 모두 느렸다. ARM64는 90.53→91.41ms였고 후보가 세 쌍에서 느렸다. 두 아키텍처 모두 공개판은 브리지를 로드하지 않았고 후보는 집계가 끝날 때 이미 로드한 상태였다. 두 플랫폼에서 최초 트레이 생성의 관리 할당은 275,832→277,584바이트였다. [같은 실행의 프로세스별 첫 생성과 브리지 상태](verification/2026-11-30/windows-d7b51-tray-loaded.json)


`31b190fb`에서 Windows x64 공개판과 후보는 각각 새 프로세스 5회 모두 컨트롤 창을 전면으로 가져왔고 앱 알림 아이콘과 두 독립 Win32 대조 아이콘이 등록됐다. ARM64에서는 같은 사용자 세션에 Explorer와 작업 표시줄이 있었지만 양쪽 5회 모두 전면 창이 `Microsoft.Windows.CloudExperienceHost_cw5n1h2txyewy!App`에 머물렀다. 전면 전환과 세 아이콘 등록은 매번 실패했다. 해당 실행의 ARM64 원본 작업은 셸 등록 검사에서 실패했고 두 설치 작업은 통과했다. 별도 실행 `46342244160`의 ARM64 설치 작업은 GitHub가 러너 연결 단절을 보고해 설치 결과를 확인할 수 없었다. [실제 창 소유자, Win32 컨트롤과 러너 주석](verification/2026-11-30/windows-tray-foreground-owner.json)

### Windows 로컬 사용량 재스캔

Codex 원본·아카이브의 동일 이벤트와 Claude 스트림 수정은 Rust에서 합친다. 이미 읽은 파일의 객체와 순서가 그대로인 경우 이벤트를 다시 조립하는 작업을 생략한다. 반환 목록을 호출자가 변경해도 다음 스캔에는 영향을 주지 않으며, 시간대별 사용량과 첨부 파일의 공개 시각은 매번 다시 평가한다.

로컬 Apple Silicon에서 공개판·직전·후보의 관리 어셈블리와 실제 디스크·SQLite를 독립 비교했다. 합성 파일 34개의 변경 52회, 버전별 명령 236개, 처리 중 취소 6회와 선취소 4회, 반환 목록 변경 15회 및 3×3 교차 재열기에서 저장값과 순서가 일치했다. 별도 비교는 극단값·동시각을 포함한 Claude 수정 16,384건과 스캔 21단계를 확인했다. 같은 직전 Rust 빌드 대비 이벤트 8,192개의 반복 스캔 중앙값은 Codex 3,317→118µs, Claude 3,917→395µs였고, 이벤트 8개의 첫 스캔은 두 공급자 모두 후보가 더 오래 걸렸다. 정식 하네스는 `INCONCLUSIVE`였다. [데이터·복원·범위별 시간 및 할당](verification/2026-11-30/windows-usage-merge-local.json)

`448db6f4` x64에서 공개판과 후보의 Windows 전체 스캔 21단계, 정수·날짜 경계 16,384개 및 두 SQLite 파일 교차 재열기가 일치했다. 공개판→후보 순으로 2,048개 이력의 반복 스캔 중앙값은 Codex 2,277→519µs, Claude 3,240→749µs였다. 양쪽 MSI 패키지는 통과했다. ARM64 전체 .NET 테스트는 4,660개 통과, 1개 실패였다. 실패한 기존 스냅샷 왕복 테스트는 고유 경로에 처음 게시하는 도중 파일 공유 위반을 받았다. 이 실행에서는 ARM64의 후속 스캐너 비교가 진행되지 않았다. [스캐너 원격 표본, 양쪽 패키지 및 별도 테스트 실패](verification/2026-11-30/windows-448db-usage-and-package.json)

사용량 스캐너가 수정 기록을 합쳐 새 객체를 만든 경우, 마지막 반환 목록을 놓은 뒤 GC가 그 사본을 회수할 수 있게 했다. 원본 이벤트만 정렬한 경우에는 참조 배열을 유지한다. Apple Silicon .NET에서 8,192건을 읽고 스캐너를 살린 채 해당 필드만 해제했을 때, 직전→후보의 보유량 중앙값은 Codex 4,892,792→65,608바이트, Claude 1,245,208→0바이트였다. 독립 검토에서 공개판·직전·후보의 파일 수정·삭제·재발견 14단계 결과와 날짜 오프셋이 일치했다. 외부에 반환한 목록을 계속 보유해도 GC가 내부 합성 배열을 세 조건 모두 회수했다.

`fefe607e`의 실제 Windows에서 8,192건을 완전 GC 직후 다시 읽은 공개판→후보 중앙값은 x64 Codex 5.21→0.69ms, Claude 11.08→6.17ms였고 ARM64는 각각 5.92→0.80ms와 10.50→4.38ms였다. 이때 전체 관리 힙 증가량은 후보가 두 아키텍처 모두 Codex에서 82,416바이트, Claude에서 424바이트 더 컸다. GC 후 Claude 재합성에 든 할당도 호출당 3,036,392→3,080,992바이트였다. 3개 새 프로세스에서 공급자마다 6번씩 측정했다. 로컬 8건의 Claude에서는 완전 GC 직후 직전 강한 캐시 124.5µs, 후보 191.4µs였고 따뜻한 반복은 각각 99.2µs와 93.9µs였다. [GC 조건, Windows 양쪽 아카이브, 독립 검증](verification/2026-11-30/windows-scanner-retained-heap.json)

### Windows 프로젝트·세션 목록

`5d80122a`의 x64 Windows 패키지 CI에서 공개판과 후보가 122개 프로젝트와 121개 세션을 표시했다. 마지막 행까지의 키보드 이동, 세부 화면과 뒤로 가기, 기간 변경, 새로고침, 검색과 창 크기 변경 등 7개 검사가 양쪽에서 통과했다. 394×521 화면 2쌍과 684×521 화면 1쌍에서 compositor와 물리 화면 픽셀이 모두 일치했다.

공개판 데이터로 실행한 960개 목록 조건에서 표시 행 12,234개와 이벤트 참조 548,544개가 일치했다. 별도 .NET 검토는 이벤트의 소속과 순서 6,396,434개, 동시 호출 220회, 실제 범위 또는 검색을 바꾼 30개 상태를 확인했다. Apple Silicon의 기본 JIT 및 계층 컴파일을 끈 조건별 행 구성 비용을 기록했다. 이 Windows 실행은 클릭 시간 수집을 추가하기 전의 패키지다. 하네스 판정은 `INCONCLUSIVE`였다. [Windows 실제 화면, 관리 호스트와 Rust ABI의 독립 비교 및 측정](verification/2026-11-30/windows-dashboard-entity-lists.json)

`070bc7cd`에서는 두 Windows 패키지의 설치·복구·제거·롤백이 통과했다. 양쪽의 목록 3쌍과 행동 7개가 일치했다. ARM64는 compositor가 소유한 화면의 픽셀을, x64는 compositor와 실제 화면 픽셀을 비교했다. 공개판→후보 순으로 첫 프로젝트 화면은 x64 70.97→70.33ms, ARM64 119.85→110.53ms였고 첫 세션 화면은 각각 91.47→89.53ms, 134.60→121.61ms였다. 첫 화면은 버전당 한 번 측정했다. 일곱 번 측정한 단일 세션 검색 중앙값은 x64 10.13→10.39ms, ARM64 10.50→11.46ms였다. [목록별 전체 표본·할당·픽셀](verification/2026-11-30/windows-070bc-entity-native.json) · [양쪽 Windows 설치 패키지](verification/2026-11-30/windows-070bc-package.json)

### Windows 대시보드의 작업·프로젝트 이름

대시보드는 읽기 전용 SQLite의 스레드 ID를 Rust에서 기존 형식의 SHA-256 키로 변환하고 원래 이름·프로젝트·보관 여부를 적용한다. Apple Silicon의 별도 검토에서 공개판과 105개 상태, 8,008행의 키와 순서가 같았다. Windows x64와 ARM64는 각각 CNG의 다이제스트/출력 경계 1,148개와 잘못된 입력 6개를 확인했다. `22895f0c`의 실제 WPF에서 작업과 프로젝트 이름 화면 각각 394×551의 compositor 픽셀과 검색 대상 이름·세부 화면·계층·누락 시 기본값·원본 DB 보존을 포함한 5개 검사가 공개판과 일치했다. x64는 실제 화면 픽셀도 같았다.

8,192행에서 두 행마다 세 대소문자 변형을 요청하고, 정상 사용량 스캔 뒤 SQLite를 조회한 새 프로세스 24개를 비교했다. `22895f0c` 첫 호출 중앙값은 공개판→후보 기준 x64 154.27→145.62ms, ARM64 163.49→162.05ms였다. 반복해서 읽은 시간은 각각 95.49→75.32ms, 100.18→62.74ms였다. 앞선 두 x64 실행의 반복 중앙값은 74.72→78.56ms와 64.51→71.90ms였다. ARM64의 첫 번째 원격 실행에서도 첫 호출이 158.02→159.59ms였다. 이 수치는 디스크 데이터로 이름을 찾는 시간이며 화면 그리기는 별도로 비교했다. x64의 첫 조회에서 할당한 메모리는 세 변형을 모두 요청하면 21,965,832→13,038,288바이트, 한 변형만 요청하면 18,073,280→8,139,224바이트였다. [세 실행의 측정·픽셀·네이티브 ABI 및 별도 검토](verification/2026-11-30/windows-analytics-label-metadata.json)

### Windows 대시보드의 중형 세션 갱신

대시보드 타이머가 8개 또는 64개 세션을 갱신하는 경로를 공개판과 직전 단일 세션 개선판에서 비교했다. Apple Silicon 독립 검토에서 최초 세 번의 전환을 합한 중앙값은 공개판→직전→후보 기준 8개가 2.157→5.041→3.026ms, 64개가 2.236→5.283→2.838ms였다. 후보는 직전보다 빨라졌고 두 조건 모두 공개판보다 초기 비용이 더 들었다. 각 로드 상태의 독립 입력 1,044개는 게시 시점, 객체 참조, 알림과 오류 203개까지 세 버전에서 일치했다. [호스트별 성능 및 독립 검증](verification/2026-11-27/windows-activity-medium-local.json)

### Windows 활동 기록의 턴 판독과 파일 지문

Windows x64와 ARM64에서 공개판·직전 후보·Rust가 각각 1,980개 경계 출력과 파일 18상태에서 일치했다. 2,600개 직접 판독의 반복 중앙값은 직전→Rust 기준 x64 6.50→1.31 ms, ARM64 5.71→1.43 ms였고, 관리 힙 할당은 464,616→40바이트였다. 실제 약 81 kB Codex 파일의 최초 판독은 x64 공개판 0.37 ms, 직전 1.78 ms, 후보 1.79 ms였다. ARM64는 각각 0.54, 2.31, 2.34 ms였다. 파일 지문 후속판은 양쪽 Windows에서 전체·접두 해시 108개와 취소·오류 7개를 공개판과 대조했다. 변경 없는 약 81 kB 파일은 Claude 67,152→1,376바이트, Codex 67,416→1,640바이트를 할당했다. Windows용 공유 JSON 모듈이 빠져 실패했던 빌드와 ARM64 셸 및 별도 MSI 판정도 실행별로 기록했다. [원격 산출물, 전체 조건별 시간 및 독립 검증](verification/2026-11-30/windows-turn-parser-and-fingerprint.json)

Apple Silicon의 실제 SQLite에서 이름 8,192개가 일치한 대시보드 조회를 버전별 새 프로세스 24개로 비교했다. 확인된 개수로 결과 딕셔너리 용량을 미리 확보하면 표기 변형 전체를 담는 첫 조회는 49.775→49.804 ms, 반복 조회는 18.293→17.975 ms이고 할당은 533,336바이트 감소했다. 독립 실행에서는 원본 행의 중복, 검색되지 않는 항목, 취소와 복구를 포함한 9개 경우의 순서와 내용이 같았다. [공개판·직전·후보 수치와 독립 SQLite 비교](verification/2026-11-30/windows-dense-label-capacity.json)

### Windows 스냅샷의 원자적 게시

앞선 ARM64 실행에서는 첫 스냅샷을 옮길 때 공유 위반이 발생했고, 로그에는 파일 점유자가 기록되지 않았다. Windows x64·ARM64에서 최초 쓰기와 삭제 핸들 확보 사이에 같은 파일을 여는 순서를 고정했다. 파일 삭제를 공유하지 않는 경쟁 핸들이 먼저 열리면 기존 writer는 처음 게시할 때와 기존 파일을 교체할 때 모두 7번 대기한 뒤 오류 32를 반환했다. 원래 스냅샷과 준비 중인 데이터는 보존됐다.

`31b190fb`의 제품 writer는 파일을 만들 때 삭제 권한도 함께 요청한다. 두 아키텍처의 동일한 네 가지 충돌 조건에서 경쟁 핸들이 오류 32를 받았고 제품은 대기 없이 완성된 데이터를 게시했다. 아키텍처별로 초기 핸들 조합 16개, 처음과 교체를 포함한 후속 조합 100개, 기존 실패 테스트를 새 프로세스에서 12회 확인했다. 두 MSI의 설치·복구·삭제 15가지와 공개판 업그레이드·롤백 6단계도 통과했다. 독립 검토에는 최종 소스 해시와 IL의 권한 마스크 및 예외·소유권 12가지가 포함된다. 이 실행에서 권한 거부 분기는 관리 API 대역으로 검증했다. [Windows 원본 아카이브, 패키지별 설치 실측과 독립 검토](verification/2026-11-30/windows-snapshot-staging-access.json)


`22895f0c`의 실제 Windows x64·ARM64에서 파일의 삭제 권한을 거부하고 부모의 자식 삭제 권한을 허용하면 최초 게시·교체가 모두 첫 시도에 성공했다. 양쪽에서 두 권한을 함께 거부하면 기존 쓰기 핸들로 파일을 완성하고, 원래 대상 바이트를 보존한 채 7회 대기 후 접근 거절을 반환했다. 권한 복원 뒤 같은 파일을 게시할 수 있었다. Windows가 처음 추가한 자동 상속 플래그와 ACE 전체 바이트를 비교했고, 이후 변경·복원 주기의 SDDL은 완전히 같았다. 두 아키텍처 각각 네 권한 조합·100개 핸들 조합·16개 writer 순서 및 지정 회귀 12회가 통과했다. 같은 실행의 x64 전체 테스트에서는 다른 최초 쓰기 `ProviderAccountMetadataTests.MetadataRoundTripAndLegacyAbsenceAreCompatible`가 공유 위반으로 한 번 실패했다. 이 실패에는 파일 점유자와 삭제 핸들의 상태가 기록되지 않았다. [네이티브 접근 제어와 별도 회귀](verification/2026-11-30/windows-snapshot-dacl-native.json)

`88d679ec`에서 Windows x64와 ARM64 각각 공개판과 후보의 최초 쓰기와 교체를 확인했다. 단일 작업 및 동시 작업 8개에서 각 조합을 160회 실행한 결과, 총 2,560회의 최종 바이트가 모두 일치했다. 재시도, 삭제 핸들 확보 실패, 권한 대체 경로 진입은 0회였다. 앞선 오류 32의 파일 점유자는 여전히 미상이다. 이 실행의 Windows x64 전체 작업과 두 MSI 설치 작업은 통과했다. ARM64 소스 작업에서는 알림 영역의 셸 아이콘 등록 비교가 실패했다. [처음 쓰기·교체와 작업별 결과](verification/2026-11-30/windows-snapshot-first-write.json)

### Windows CLI 실패와 설치 검증

`7084e802`의 Windows x64·ARM64 CI에서 긴 소수 백분율이 있는 비용 이력의 JSON 출력은 통과했다. 같은 스냅샷의 사용량 텍스트 출력에서 공개 CLI가 종료 코드 0을 반환했고, 호환 호스트를 제거한 Rust CLI는 해당 호스트를 찾지 못해 종료 코드 1을 반환했다. 두 작업 모두 여기서 멈춰 WPF 세션 갱신과 업데이트 버전 선택의 시간 측정값은 없다.

별도 설치 작업에서는 두 아키텍처 모두 MSI 수명 주기 15개, MSIX 6개, 공개판 설치부터 업그레이드·롤백까지 6단계를 통과했다. 공개판 대비 설치 파일 합계가 x64에서 3,914,816바이트, ARM64에서 4,010,551바이트 감소했다. [두 호스팅 작업의 결과와 검증된 설치 아카이브](verification/2026-11-27/windows-7084-native.json)

### Windows 배포판의 런타임과 숫자 검증

공개 v2.1.41의 x64·ARM64 ZIP에서 GUI와 CLI 실행 파일의 .NET 번들 정보를 확인했다. CLI는 Microsoft.NETCore.App 10.0.15를 포함하며, GUI는 같은 버전의 WindowsDesktop.App도 포함한다. 두 CLI의 SHA-256은 앞서 실제 공개 MSI를 설치해 기록한 값과 일치했다. 공개 소스를 .NET 10.0.12에서 빌드하면 ±2⁻²⁵와 ±2⁻⁹⁵⁸가 0 쪽으로 인접한 값과 같은 JSON으로 출력된다. 10.0.15에서는 원래 숫자로 읽힌다.

`30f3c5db`의 양쪽 Windows CI에서 비용 이력 JSON·텍스트, Rust 직접 경로의 정확한 숫자, 관리 호스트 표준입력 경로가 통과했다. 이어지는 .NET 테스트는 크기 기준을 2바이트 크게 잡아 4,661건 중 1건이 실패했다. MSI 작업은 공개 실행 파일이 네 숫자를 모두 이웃값으로 내놓는다고 가정해 후보로 업그레이드하기 전에 중단됐다. 이 실행에서는 중형 WPF 갱신과 업데이트 선택의 성능을 측정하지 못했다. 수정한 MSI 검사는 필드별 비트와 실행별 전체 출력·종료 상태를 대조한다. [Windows 실패 로그, 실제 배포 파일 해시, 두 런타임의 비교](verification/2026-11-27/windows-30f3-native.json)

### macOS 사용량 설정의 세션 목록

격리한 공개판과 Universal 후보에 같은 세션 114개를 넣어 설정의 사용량 화면을 비교했다. 접기·펼치기·검색·결과 없음·검색 삭제·다시 접기에서 표시 행은 순서대로 5·100·5·0·100·5개였다. 각 행의 제목·모델·사용 비율·토큰 수, 전체 일치 건수, 버튼 상태가 같았다. 비교한 네 상태의 목록 영역은 0픽셀 차이였다. 빈 화면은 창 전체도 동일했고 나머지 세 상태에서는 목록 밖의 픽셀 차이가 남았다. 1,000건 중 5건을 정렬하는 시간 중앙값은 Apple Silicon에서 1.269ms에서 0.008ms로 줄었다. [검증과 원측정값](verification/2026-11-30/macos-settings-session-ranking.json) · [공개판 검색 화면](verification/2026-11-30/settings-session-search/public.png) · [후보 검색 화면](verification/2026-11-30/settings-session-search/candidate.png)

Claude 사용량 분석은 파일별로 답변이 오기 전까지 사용자 메시지를 날짜별로 보관하고, 같은 답변에 속한 여러 기록을 한 번만 집계한다. 공개판과 Rust 후보의 파서 관측 26,434개와 파일 기반 차트 196개가 Apple Silicon과 Rosetta에서 각각 일치했다. 독립 비교에는 답변 전 복사·분기와 기록 파일의 추가·교체·축소·재시작이 포함됐다. 10,080행 합성 입력의 중앙값은 공개판 301.92ms, 직전 후보 15.83ms, 신규 후보 14.88ms였다. [동등성과 5회 원측정값](verification/2026-11-30/macos-claude-usage-activity.json)

공개 앱과 세션 목록 변경까지 포함한 후보를 같은 Apple Silicon Mac에서 번갈아 시작했다. 새 프로필에서 노치가 처음 나타날 때까지의 중앙값은 251.22ms와 251.47ms, 같은 프로필 재시작은 276.87ms와 262.08ms였다. 빈 프로필로 30초씩 세 번 측정한 주 프로세스의 유휴 CPU 중앙값은 0.675%와 0.238%, 물리 풋프린트는 23.02MiB와 22.28MiB였다. 시스템 캐시는 통제하지 않았다. 전원 어댑터 사용 중이어서 배터리 지속 시간은 미측정이다. [전체 앱 원측정값과 실행 파일 해시](verification/2026-11-30/macos-whole-app-120190ca.json)

### iPhone Island 서비스 선택기의 Relay 명령

기본 Worker의 Rust/Wasm이 선택기 열기·닫기, 구형 페이지 이동, 전체 목록, 뒤로, 그룹 진입, 서비스 고정·해제를 결정한다. 현재 화면에 대한 탭을 처리할 때는 이전 화면의 빠른 선택 목록 계산을 생략하고, 저장을 마친 응답에서 새 목록을 계산한다. 공개판·직전·후보에서 로컬 HTTP 25개 요청의 응답과 저장 화면이 같았다. SQLite를 사용하는 workerd 15개로 업그레이드·롤백을 포함한 다섯 순서를 비교했다. 각 순서에서 복원된 세 화면을 SQLite 파일에서 직접 확인했다. 독립 검토의 연속 명령 30,360개에서도 다음 화면·예외·입력이 일치했다.

서비스 100개에서 선택기 열기·닫기 요청의 CPU 중앙값은 직전 1.635ms, 후보 1.436ms였다. 서비스 4개에서 그룹 이동은 1.074ms와 1.119ms였다. 읽기 전용 대조군도 실행마다 차이가 있었고, 두 버전의 SQLite 읽기·쓰기는 같았다. 실제 Cloudflare의 CPU·배터리 측정은 포함하지 않았다. Wrangler 로컬 패키지의 gzip 크기는 27.46KiB에서 28.33KiB가 됐다. [실행 조건과 화면·복원·비용 비교](verification/2026-11-30/relay-picker-actions.json)

### macOS의 위젯·CLI·모바일용 사용량 발행

선택한 공급자의 숫자와 날짜를 검사하고, 비용·사용률·최신성 간격이 JSON에 쓸 수 없는 값이면 그 공급자만 사용 불가로 표시한다. 공개판·직전·후보에서 아키텍처별 392개 출력을 비교했고, 독립 검토에서는 각 실행 파일로 합성 스냅샷 320개를 쓰고 다시 열었다. 실제 공개판과 후보 Universal 앱에 포함된 CLI를 Apple Silicon·Rosetta에서 실행한 208개 명령도 JSON·오류·종료 코드가 일치했다. 공급자 8개를 선택한 합성 카탈로그의 발행 준비 비용 중앙값은 공개판 607.46µs, 직전 197.13µs, 후보 17.38µs였다. 이 측정에는 위젯 표시와 네트워크 전송이 포함되지 않는다. [검증·실행 파일 해시·원측정값](verification/2026-11-30/macos-companion-publication.json)

### iPhone Live Activity 등록·재개·중지

기본 Relay의 Rust/Wasm은 iPhone의 활동 등록과 토큰 회전, 수동 표시 재개·중지, 시작 토큰 등록·해제에서 읽을 행과 저장·예약 순서를 결정한다. 한 iPhone에 종료 대기 중인 활동이 쌓이면 16개 한도와 기존 종료 상태에 따라 공개판과 같은 오류를 반환한다. 공개판·직전·후보의 실제 HTTP 명령 68개에서 SQLite 읽기 416회, 쓰기 179회가 같았다. 저장 도중 실패하는 여덟 지점, 두 iPhone과 같은 iPhone의 동시 명령, 네 가지 업그레이드·롤백 조합에서 재시도와 복원 후의 행·푸시도 대조했다.

독립 검토에서는 521개 명령과 실제 SQLite 재연결 420회 이후의 상태가 일치했다. 시작 토큰 회전 한 요청의 CPU 중앙값은 최종 외부 HTTP 측정에서 직전 0.543ms, 후보 0.529ms였다. 활동 토큰 회전에서는 0.428ms, 0.444ms였다. 전체 성능 향상은 확정하지 않았다. Wrangler 로컬 패키지 gzip 크기는 28.33KiB에서 29.66KiB가 됐다. [공개판·후보의 등록 상태, 복원과 CPU 측정](verification/2026-11-30/relay-activity-registration.json)

### macOS 노치 세션 목록과 접기·펼치기

대기·작업 중 세션, 하위 에이전트, 복원한 부모의 표시 순서와 깊이를 Apple Silicon·Rosetta에서 각각 2,772개 출력으로 비교했다. 독립 검토는 5,299개 세션과 8개 표시 한도를 비교했고 후보에서 40,009단계까지 반복 처리했다. 실제 SwiftUI 세션 목록에서 공개 소스·그래프 단독·최종 후보의 접힘·펼침·재접힘 화면은 두 아키텍처 모두 RGBA 전체가 일치했다. 실제 마우스 동작을 사용했다. 단독 창의 외부 접근성 조회로 개별 버튼의 레이블을 읽는 검사는 미확인이다.

Apple Silicon에서 45번씩 갱신한 창의 6회 교차 측정 결과, 세션 1개·12개·60개에서 갱신당 CPU 중앙값은 공개 소스 0.195·1.878·2.276ms, 후보 0.126·1.808·1.317ms였다. 12개에서 그래프만 바꾼 중간 버전은 1.610ms였다. 일반 Universal 패키지의 두 실행 슬라이스에서 세션 그래프와 SQLite 읽기 함수를 확인했다. [전체 원측정·독립 검토·화면 해시](verification/2026-11-30/macos-notch-sessions.json) · [공개 소스 화면](verification/2026-11-30/macos-notch-sessions-public.png) · [후보 화면](verification/2026-11-30/macos-notch-sessions-candidate.png)

### macOS Codex 세션 카탈로그

Rust가 하위 에이전트의 최상위 대화를 한 번씩 찾는다. 보관된 부모와 누락된 부모의 기존 제목을 유지하고, 순환에 들어간 경로에는 최상위 대화를 표시하지 않는다. 실제 SQLite 카탈로그에서 Apple Silicon과 Rosetta 각각 270개 조회·14,595개 행을 공개 소스와 비교했다. 독립 검토의 83개 상태·15,620개 행은 WAL 커밋·롤백, 조회 64회·배치 128개 경계와 순환을 포함한다. 600개 세션 조회의 CPU 중앙값은 평면형 4.355→4.146ms, 부모 하나 5.749→5.608ms, 연쇄 41.485→5.572ms, 순환 72.840→5.515ms였다.

검사한 두 Universal 앱은 합성 로그 114개의 세션 ID와 토큰 수를 똑같이 저장했고 원본 카탈로그 바이트가 유지됐다. 공개 앱→후보→공개 앱과 백업 복원·재생에서 버전 18 SQLite 무결성 검사를 통과했다. 이 빌드의 설정 창 비교는 로컬 화면 잠금으로 미확인이다. [SQLite 상태·체인별 비용·패키지와 롤백 기록](verification/2026-11-30/macos-thread-catalog.json)

### iPhone 대시보드의 스냅샷 수신과 복원

iPhone은 CodeRim Keychain의 연결 정보로 Relay에서 현재 스냅샷을 다시 가져온다. 소스에서 빌드하는 앱과 위젯의 스냅샷 조회·화면 변경 응답은 URLSession이 전달하는 조각 단위로 Rust가 수신한다. 별도의 스냅샷 파일을 만들지 않는다. iPhone 17 Pro 시뮬레이터에 전용 CA를 설치하고 로컬 HTTPS 서버로 공개판·직전·후보를 비교했다. 세 버전 모두 524,288바이트를 표시했고, 한 바이트를 더 받거나 사용자가 취소하면 지연 중인 마지막 조각 전송 전에 연결이 닫혔다. 기존 외부 Rust 아카이브도 같은 응답을 읽었다.

공개판으로 저장한 합성 연결은 후보로 바꾸고 공개판으로 돌아와도 같은 공급자와 선택 상태를 표시했다. 다음 폴링 이후 공급자 선택 화면 1,206×2,622픽셀은 공개판과 후보가 모두 같았고, 공개판 두 실행은 화면 하단 209픽셀이 달랐다. 첫 폴링 전에는 공개판에서 일시적인 `cancelled` 표시도 관찰했다. 시뮬레이터의 32KiB 조회·디코딩 CPU 중앙값은 공개판 627µs, 직전 577µs, 후보 206µs였다. 512KiB에서는 6.61ms, 6.54ms, 0.90ms였다. 실기기 배터리와 운영망 지연은 측정하지 않았다. [응답·화면·CPU·독립 수명 검토 기록](verification/2026-11-30/ios-snapshot-transport.json)

### macOS 공급자 아이콘과 설치 패키지

노치에 표시하는 11개 아이콘의 좌표 1,953쌍을 Rust의 읽기 전용 데이터에 저장했다. Apple Silicon과 Rosetta에서 공개 소스와 후보의 좌표 비트, 실제 SwiftUI 경로 156개와 이미지 312장이 각각 일치했다. 독립 검토에서도 아키텍처별 경로 1,176개의 명령 209,496개와 렌더링한 339,164픽셀이 일치했다.

Apple Silicon에서 4,000회씩 경로를 만든 7회 측정에서 네 아이콘 모두 공개 소스보다 빨랐다. 직전 후보와 비교하면 크기가 변하는 OpenAI는 8.72→6.73µs, Copilot은 10.01→8.82µs였고, Claude는 4.57→4.81µs, Ollama는 14.79→15.87µs였다. Universal 실행 파일과 앱 내 일반 파일의 합은 각각 직전 패키지보다 96바이트 커졌다. 로컬 ZIP과 DMG를 각각 임시 위치에 설치해 체크섬, ad-hoc 서명, 위젯, 재시작 도우미와 CLI 116건을 확인했다. [아이콘·설치·크기·원측정](verification/2026-11-30/macos-provider-artwork.json)

같은 경로와 규칙으로 집계한 `5a4d5555`의 제품 소스는 121,349줄이다. Rust 22,378줄(18.441%), Swift 48,055줄, C# 45,525줄, JavaScript 5,004줄, Objective-C 211줄, XAML 165줄, C++ 11줄이다. 주석·빈 줄·제품 모듈 내부 테스트를 포함한다. [기준 버전과 언어별 집계](verification/2026-11-26/production-source-lines.json)

### iPhone과 Mac의 Claude·OpenAI 도형 원본

iPhone 앱과 Live Activity가 사용하는 Claude·OpenAI 도형은 Mac과 같은 Rust 좌표 테이블에서 읽는다. 공통 테이블은 9개 윤곽에 363점, 5,856바이트다. 실제 iPhone용 arm64 Release 앱과 확장에서 이 테이블을 각각 한 번씩 찾았고 Mac 전용 도형 9개의 윤곽은 없었다. 직전 대비 실행 파일은 앱 1,824바이트, 확장 2,272바이트 늘었다. 외부 기존 아카이브를 지정한 빌드도 통과했다.

iPhone 17 Pro 시뮬레이터에서 공개판·직전·후보의 경로 148개와 SwiftUI 이미지 72개가 같았다. SpringBoard에서 Codex와 Claude를 차례로 선택했고, 펼친 화면·축소 화면·선택 목록·앱 미리보기의 도형 영역 7개에서 공개판 대비 차이는 0픽셀이었다. 새 프로세스 11쌍의 경로 생성 CPU 중앙값은 직전→후보 기준 Claude 2.80→2.75µs, OpenAI 5.72→5.63µs였다. 전체 SwiftUI 뷰 렌더 시간은 도형에 따라 달랐고 실기기 배터리는 측정하지 않았다. [화면 영역·원측정값·기기 실행 파일과 독립 검토](verification/2026-11-30/ios-shared-provider-artwork.json)

### 이전 이름으로 설치된 macOS 앱의 재실행

임시 위치에 설치한 합성 `CodexMeter.app`을 `CodeRim.app`으로 바꿀 때 공개판·Rust 후보 모두 디렉터리 inode를 보존하고 새 앱을 한 번 열었다. 잘린 신호나 EOF에서는 두 버전 모두 다시 열지 않았다. 기존 업데이트 버튼의 별도 재실행 동작과 ZIP·DMG의 도우미 서명도 확인했다.

사용자가 선택한 대기 한도는 60초다. 이전 프로세스가 그 안에 종료되면 새 이름의 앱을 한 번 열고, 계속 실행 중이면 도우미가 종료된다. 합성 앱에서 이전 프로세스를 62.03초 후 종료하자 공개판은 Apple Silicon과 Rosetta에서 각 한 번 열었고, Rust 후보는 두 환경 모두 재실행을 중단했다. 공개판의 300회 확인 루프가 이 Mac에서 60초를 넘긴 데 따른 승인된 차이다. [정상 재실행·취소·지연 종료·설치 결과](verification/2026-11-30/macos-legacy-rename.json)

### macOS 사용량 그래프의 날짜 범위와 달력

SQLite가 분석 결과를 만들 때 같은 기간의 시작일을 두 번 계산하던 경로를 통합했다. Rust가 오늘·7일·30일·전체의 버킷을 정하고 Foundation이 사용자 달력과 시간대로 날짜를 더한다. Apple Silicon과 Rosetta 각각 16개 달력·10개 시간대의 7,680개 범위와 189,577개 버킷이 공개판과 비트 단위로 같았다. 각 아키텍처에서 기존 SQLite 데이터 276개 결과·오류도 일치했다.

독립 검토에서는 날짜선·야간·3시간 시계 변경과 윤월을 포함해 공개·직전·후보의 SQLite 스냅샷 736개와 버킷 62,223개가 일치했다. 240개 사용량 행을 읽는 실제 조회의 CPU 중앙값은 오늘 144.4→120.8µs, 7일 157.1→133.2µs, 30일 221.9→197.3µs였다. 전체 기간의 경과 시간은 5.925→5.934ms로, 이 측정에서 전체 기간이 빨라졌다고 판단하지 않았다. [세 버전의 경계·저장 결과·원측정·독립 검토](verification/2026-11-30/macos-analytics-calendar.json)

### macOS 공급자 새로고침 중 표시 순서

32개 공급자가 동시에 새 결과를 반환했을 때 실제 사용량 저장소의 전체 새로고침 CPU 시간 중앙값은 직전→후보 기준 Apple Silicon 702→540µs, Rosetta 1,208→933µs였다. 공급자 하나에서는 Apple Silicon 22.67→23.17µs, Rosetta 39.17→38.70µs로 방향이 달랐다. 공개판·직전·후보를 두 아키텍처에서 비교해 복원, 등록 순서 변경, 중복 ID, 요청 합치기, 연결 해제·재연결 중 148개 Combine 발행이 같았다. 4,095·4,096·4,097개 공급자 경계에서도 순서가 같았다. 통상 Debug 구성의 저장소 순서 테스트 7개와 Universal Release 앱 서명을 확인했다. [입력·발행·CPU·패키지와 독립 검토](verification/2026-11-30/macos-provider-refresh-order.json)

### macOS 수집기의 삭제 기준 시각과 이력 세대

수집기는 스캔을 시작할 때 과거 이력을 지운 시각과 이력 세대를 같은 SQLite 읽기 트랜잭션에서 가져온다. 공개판·직전·후보의 실제 데이터베이스 객체에서 숫자·결측값·손상된 스키마·복구를 포함한 296개 결과가 Apple Silicon과 Rosetta에서 일치했다. 다른 연결이 두 값을 동시에 바꾸는 동안 세 구현은 아키텍처별로 각각 4,000회 읽었고, 서로 다른 세대의 값이 섞인 경우는 없었다.

첫 실험에서 준비된 SQL 문을 재사용하자 권한 변경, SQL 길이·명령 수 제한, 실행 중단 뒤에 공개판과 다른 결과가 나왔다. 최종 구현은 원래 두 SELECT를 매번 새로 준비한다. 두 아키텍처 각각의 독립 비교 53건에서 오류 코드·문구·값·트랜잭션 종료 상태가 일치했다. 앱은 공개판→로컬 Universal 후보→공개판 순서로 합성 이력을 읽고 추가했으며, 백업 복구 후에도 SQLite 스키마 18과 기록·식별키를 보존했다.

Apple Silicon에서 후보의 채워진 이력을 읽는 CPU 시간은 세 구현 교차 측정에서 공개 16.02µs·직전 15.99µs·후보 16.18µs였고, 저장소 기본 검증 경로에서 다시 비교한 두 구현은 공개 12.27µs·후보 11.72µs였다. 이 경로에서 일관된 Apple Silicon 성능 향상은 확인되지 않았다. [측정값·실제 앱 롤백·폐기한 오류 재현](verification/2026-11-30/macos-collector-import-policy.json)

### macOS 세션 파일 변경 알림

공개판과 후보는 Apple Silicon과 Rosetta에서 각각 경로·플래그 17,325개, 별도 검토 63,196개에서 같은 결과를 냈다. 일반 경로에서 파일 생성·수정·삭제 알림이 일치했다. 감시 대상 경로 한 건을 판정하는 CPU 시간 중앙값은 직전판 대비 Apple Silicon 9.31→3.85µs, Rosetta 15.58→6.57µs였다. /var로 등록한 경로의 파일을 삭제하면 FSEvents가 /private/var로 알리는 경우가 있으며, 이 조건에서는 공개판과 후보 모두 즉시 새로고침하지 않았다. [실제 알림·경로·CPU 비교](verification/2026-11-30/macos-session-watcher.json)

### iPhone 페어링과 설정 응답

iPhone 17 Pro 시뮬레이터에서 공개판으로 로컬 Relay에 페어링하고 후보 앱으로 업데이트해 공급자 선택을 저장한 뒤, 공개판을 다시 설치했다. 같은 Keychain 연결로 기존 기기·813토큰·선택한 공급자를 읽었다. 실제 Relay SQLite에는 계정 1개와 데스크톱·iPhone 세션 2개가 남았고 무결성 검사는 통과했다. 후보의 시뮬레이터 XCTest 51개가 통과했다. Apple Silicon에서 32KiB 설정 응답을 받는 데 쓴 프로세스 CPU 중앙값은 직전판 1.16ms, 후보 0.34ms였고, 400바이트에서는 둘 다 약 0.24ms였다. [페어링·복귀·HTTP·측정 기록](verification/2026-11-30/ios-relay-response-transport.json)

### iPhone 페어링 코드 붙여넣기

iPhone 17 Pro 시뮬레이터에서 공개판과 후보 각각의 페어링 화면에 로컬 Relay가 발급한 코드를 붙여넣었다. 두 앱 모두 설정에서 같은 이름의 컴퓨터를 표시했고, 앱 Keychain에 저장한 연결로 사용량을 다시 조회했다. 대시보드와 설정 화면의 1206×2622 캡처는 각각 시스템 시계 영역의 425픽셀에서만 달랐다. Apple Silicon에서 유효한 코드 한 건의 판독 CPU 중앙값은 직전판 5.41µs, 후보 2.81µs였다. 실제 카메라 촬영은 미검증이다. [화면 비교·코드 판독·서버 응답 기록](verification/2026-11-30/ios-pairing-envelope.json)

### Mac에서 iPhone으로 보내는 사용량 갱신

공개판과 후보의 Mac 전송 루프를 각각 로컬 Relay에 연결했다. 두 구현 모두 생성 시각만 바뀐 보고는 생략했고, 내용이 바뀐 보고에 503을 받으면 다음 15초 주기에 재시도했다. 이후 60초 하트비트에서 같은 내용을 한 번 더 전송했다. 공급자 8개·세션 6개의 내용이 그대로일 때 Apple Silicon의 전송 판정 CPU 중앙값은 직전판 77.26µs에서 후보 1.21µs로 줄었다. 공급자 수가 달라지는 경우는 기존 JSON 비교를 사용한다. [실제 요청·재시도·두 아키텍처의 비용](verification/2026-11-30/macos-desktop-mobile-heartbeat.json)

### Mac 사용량 대시보드의 프로젝트 이름

서로 다른 세션이 있는 SQLite 데이터로 공개판과 후보의 대시보드 출력을 비교했다. Apple Silicon과 Rosetta에서 각각 96개 출력이 일치했고, 읽는 도중 발생한 오류를 포함해 여섯 개 실행 파일이 같은 결과를 반환했다. 사용량 13,500건·프로젝트 96개 중 이름이 필요한 프로젝트가 6개일 때 Apple Silicon의 조회당 CPU 중앙값은 직전판 6.65ms에서 후보 2.98ms로 줄었다. 96개 모두 이름이 필요한 경우 기존 조회 경로에서 직전판 6.24ms, 후보 6.36ms였다. [데이터·독립 검토·측정 기록](verification/2026-11-30/macos-project-session-membership.json)

### Mac 업데이트 가능 여부와 재시작

공개판·직전판·후보의 실제 실행 파일로 서명 설정 107,520개와 앱 번들 360개를 비교했다. Apple Silicon과 Rosetta에서 판정이 같았다. Apple Silicon에서 일반 번들 한 건의 판정 CPU 중앙값은 직전판 2.89µs, 후보 1.27µs였다. 실행 파일을 교체하면 재시작 안내가 한 번만 열렸고 ‘나중에’로 닫혔다. Rosetta에서 앱이 방금 종료된 프로세스로 열기 요청을 보내 실패하는 경우(LaunchServices −600)도 재현했다. 해당 오류를 한 번 재시도하도록 수정한 후 정상·강제 종료 32회에서 앱이 다시 열렸다. [실제 AppKit 창·재실행·벤치마크·독립 검토 기록](verification/2026-11-30/macos-updater-recovery.json)

### Mac 노치의 세션 목록 펼치기

공개판과 Rust 후보에서 Apple Silicon과 Rosetta 각각 2,772개 상태의 그룹 경계와 표시 행이 일치했다. 실제 SwiftUI 창에서 목록을 펼쳤다가 접었을 때 세 화면의 텍스트와 픽셀도 같았다. Apple Silicon에서 루트 세션 96개를 펼친 표시 데이터의 생성 시간은 직전판 70.2µs에서 후보 56.5µs로 줄었다. SwiftUI 뷰 전체의 레이아웃 시간은 세션 수와 아키텍처에 따라 늘거나 줄었다. [화면 비교·비용 측정·독립 검토 기록](verification/2026-11-30/macos-notch-session-disclosure.json)

### Relay 요청 제한과 만료

기본 Worker의 Rust가 요청 횟수와 만료 시각을 관리한다. 살아 있는 제한에 걸린 요청은 메모리 횟수에 포함되고, 장기 제한에 걸린 요청은 SQLite 행을 보존한다. 공개판·직전·후보의 HTTP 응답과 SQLite 저장값을 대조했고, 네 번의 업그레이드·롤백·재시작 순서에서 닫힌 SQLite 파일의 행도 확인했다.

합성 상태 10,000개를 미리 채운 뒤 정상 로컬 요청 네 건을 처리한 workerd CPU 중앙값은 직전 1.48→0.61ms였다. 일부 창이 만료된 경우는 1.31→0.85ms였다. 적은 상태의 일반 요청은 측정 회차에 따라 결과가 달랐다. [요청·저장·비용 기록](verification/2026-11-30/relay-request-admission.json)

### Windows에서 활동 기록의 세션과 사용량을 읽는 경로

Apple Silicon에서 동일한 .NET 실행 환경으로 81,575바이트의 합성 Codex 기록을 처음 읽었을 때 중앙값은 공개판 113.5µs, 직전판 636.9µs, 헤더 탐색을 바꾼 후보 103.5µs였다. 큰 줄 건너뛰기, 중간 취소, 동일 파일을 열어 둔 동시 독자, 파일명에서 세션 ID를 복원하는 경우도 대조했다. [활동 모니터의 상태와 읽기 비용](verification/2026-11-30/windows-activity-session-metadata.json)

사용량 가져오기에서는 일반 세션·작업 시작 헤더 한 줄의 중앙값이 직전 1.45µs에서 후보 0.59µs로 줄었다. 공개판과 후보의 독립 비교에서 5,938개 입력, 실제 가져오기 600회와 중간 상태 5,300개가 일치했다. 작은 파일의 첫 호출에 드는 초기화 시간은 별도 측정에 남겼다. [형식별 결과·할당량·독립 검토](verification/2026-11-30/windows-codex-event-metadata.json)

### 제품 소스 언어별 집계

`2bbc9105`의 집계 대상 127,987줄 중 Rust는 26,999줄(21.095%), Swift는 49,184줄, C#은 46,032줄이다. 같은 기준으로 JavaScript는 5,385줄, Objective-C는 211줄, XAML은 165줄, C++은 11줄이다. 집계에는 주석과 빈 줄, 소스 파일 내부의 Rust 단위 테스트가 포함된다. 기능 동등성은 위의 실행 결과로 추적한다. [공개판과 개발 브랜치의 언어별 집계](verification/2026-11-26/production-source-lines.json)

### Windows 활동 모니터의 첫 세션 읽기

Windows CI에서 81,575바이트 파일을 처음 읽는 중앙값이 x64는 공개판 412.6µs에서 후보 240.3µs, ARM64는 531.8µs에서 432.6µs로 줄었다. 관리 힙 할당량은 양쪽 모두 공개판 269,880바이트에서 2,600바이트로 줄었다. 212바이트 파일은 x64 3.37→3.12ms, ARM64 3.71→3.12ms였다. 이 검사는 실제 파일과 Windows .NET 실행 파일을 사용했고, UI를 여는 데 걸리는 시간은 포함하지 않는다. [두 아키텍처의 SHA-256 검증 아티팩트와 파서·파일별 결과](verification/2026-11-30/windows-activity-owner-native.json)

### Windows 사용량 기록의 저장 키와 롤백

Windows x64·ARM64에서 공개판으로 저장한 SQLite DB를 후보가 이어 쓰고 다시 공개판으로 열었다. 복사본 로그를 함께 가져와도 17개 기록이 32개까지 늘어난 뒤 고유 키와 행 내용이 유지됐다. 각 플랫폼에서 490개 기록을 가져올 때 건당 관리 힙 할당량은 직전판 1,679바이트에서 후보 516바이트로 줄었다. x64의 건당 시간은 세 실행에서 직전→후보가 각각 5.00→5.18µs, 2.19→1.96µs, 2.42→2.21µs였다. [아키텍처별 실행, 저장 행 해시와 독립 문화권·키 비교](verification/2026-11-30/windows-event-v2-identity.json)

### Windows 로그의 모델·프로젝트와 원래 시간대

복사한 세션 로그에서 프로젝트 이름, 키로 해시한 프로젝트 ID, 시간대가 붙은 관측 시각이 공개판과 같았다. x64·ARM64에서 각각 합성 기록 976개의 결과를 대조하고, 프로젝트를 바꾼 뒤 같은 DB를 공개판으로 다시 열어 행 내용을 확인했다. Windows 경로가 포함된 컨텍스트 처리 시간은 x64에서 직전 8.75→5.15µs/건, ARM64에서 6.78→4.82µs/건이었다. 사용량과 무관한 짧은 로그 묶음은 x64에서 0.65→0.81µs/건, ARM64에서 0.55→0.48µs/건이었다. [동일 러너 비교, 독립 4,920개 사용량 이벤트 및 롤백 결과](verification/2026-11-30/windows-source-context.json)

### Windows 로그 파일 읽기와 버퍼 소유권

실제 Windows x64·ARM64에서 각각 스트림 495가지와 고정 파일·읽기 예산 56가지를 공개판과 대조했다. 920개 Codex 이벤트를 읽는 시간은 공개판에서 후보로 x64 7.78→2.94ms, ARM64 7.57→2.57ms였다. Apple Silicon의 .NET에서 이번 변경 직전과 비교하면 짧은 파일의 할당은 69,623→3,512바이트, 1.2MB 설명문 파일은 1,367,024→4,776바이트였다. 같은 Mac의 1,250개 Claude 이벤트는 기본 JIT에서 4.84→5.00ms였다. [원격 아티팩트 해시, 실행별 측정과 파일 교체·취소 검토](verification/2026-11-30/windows-borrowed-import.json)

### Relay 로컬 Worker 검증 복구

CI에서 Worker의 새 전이 의존 모듈이 빠져 SQLite 검증이 시작 전에 중단됐다. 수정 후 로컬 workerd에서 기본 픽커, 카탈로그 25개 요청, 알림 등록 7단계, 예산 프레임 492개를 다시 실행했다. 별도 검토에서 Wrangler가 묶은 의존 모듈 24개를 확인했고, 간접 의존 파일을 의도적으로 뺀 대조군에서는 로딩이 실패했다. [공개판·후보 결과, 독립 빌드 및 로컬 검증 범위](verification/2026-11-30/relay-local-worker-modules.json)

### Windows 로그에서 사용량과 무관한 줄 건너뛰기

실제 x64·ARM64에서 로그 354상태를 각각 대조했고, 엄격한 읽기와 일반 읽기에서 1,174개 이벤트가 공개판과 일치했다. 사용량과 무관한 짧은 줄의 통합 후보 비용은 직전 비교용 빌드에서 x64 0.395→0.157µs/건, ARM64 0.360→0.195µs/건이었다. 4KiB 글에서는 각각 1.592→0.276µs와 1.822→0.441µs였다. 밑줄이 반복되는 ARM64 입력에서는 0.688→0.889µs였다. [네이티브 실행별 소스·아티팩트 해시, 10,740개 ABI 입력 및 저장 결과](verification/2026-11-30/windows-source-markers.json)

### Windows 세션 가져오기의 실제 DB 롤백

실제 Windows x64와 ARM64에서 공개판·관리 코드판·Rust판은 각각 고정 파일 144상태의 결과가 같았다. 세 가지 업데이트·롤백 순서에서 각 9회 DB 전체 테이블을 대조했고, 마지막 18개 이벤트와 첨부 행을 보존했다. 앞선 실행은 Python 검증기의 열린 SQLite 핸들 때문에 임시 폴더 정리에 실패했다. 연결을 명시적으로 닫은 뒤 두 환경에서 검증과 정리를 마쳤다. [네이티브 출력·SQLite 행 해시와 검증기 수정 근거](verification/2026-11-30/windows-codex-ledger-native.json)

### Apple Silicon 전체 앱 실행·유휴·배터리 재측정

공개 v2.1.41과 범용 후보 `fe2305af`를 같은 Mac에서 교차 실행했다. 다섯 쌍의 첫 노치 표시 중앙값은 새 프로필 541→500ms, 다시 연 프로필 497→545ms였다. 30초 유휴 세 쌍에서 프로세스 CPU는 0.713→0.252%, physical footprint는 22.45→21.45MB, RSS는 66.76→82.54MB였다.

전원 어댑터를 분리한 상태에서 72초씩 10구간을 측정했다. 합성 로그를 세 번 갱신한 구간의 앱 프로세스 에너지 중앙값은 1.480→0.228J였다. 기기 전체의 배터리 원시 용량 감소량 중앙값은 공개판 21, 후보 23.5, 앱을 띄우지 않은 대조군 22였다. 다른 프로세스와 컴파일러 부하가 달라 기기 배터리 지속 시간의 개선은 확인되지 않았다. [원시 측정 해시·빌드 식별자·구간별 부하와 DB 검증](verification/2026-11-30/macos-whole-app-fe2305af.json)

같은 두 앱을 상주 관측기로 다시 측정했다. 첫 쌍을 별도 기록한 다음 여덟 쌍에서 노치 표시 중앙값은 새 프로필 789→563ms, 다시 연 프로필 539→489ms였다. 재실행 30초 후 세 쌍에서 RSS 중앙값은 23.07→22.59MB, physical footprint는 21.33→20.42MB였다. 앞선 측정과 비교하면 재실행 시간과 RSS 차이는 방향이 달랐고, physical footprint는 두 측정 모두 후보가 낮았다. [같은 바이너리 해시·개별 측정·관측 방식](verification/2026-11-30/macos-whole-app-fe2305af.json)

`883876b3`의 제품 소스 집계는 131,080줄이다. Rust 29,245줄(22.311%), Swift 49,496줄, C# 46,393줄, JavaScript 5,559줄, Objective-C 211줄, XAML 165줄, C++ 11줄이다. 주석·빈 줄·소스 내부 테스트를 포함한다. [기준 버전과 언어별 집계](verification/2026-11-26/production-source-lines.json)

### Windows에서 밑줄이 연속되는 사용량 로그

밑줄이 많은 줄에서 사용량 표식이 시작될 수 있는 위치부터 검사하도록 수정했다. 독립 비교에서 원시 입력 46,107개와 실제 가져오기 160상태가 일치했다. Windows 각 아키텍처에서는 354상태와 1,174개 이벤트가 일치했다. 연속 밑줄 입력의 건당 중앙값은 ARM64에서 공개 소스판 0.680µs·비교 커밋 1.412µs·후보 0.403µs, x64에서는 각각 0.630·0.972·0.825µs였다. [아키텍처별 결과·비교 커밋·원본 해시](verification/2026-11-30/windows-dense-markers.json)

### Windows 사용량 폴더의 재스캔 비용

같은 폴더에 파일 480개가 있고 내용이 바뀌지 않았을 때, 한 번 스캔하는 데 쓴 관리 힙 할당이 x64·ARM64 모두 공개판 416,504바이트에서 통합 후보 348,648바이트로 줄었다. 경과 시간 중앙값은 x64 32.11→31.25ms, ARM64 41.66→40.24ms였다. 로컬에서는 폴더 교체, 이름 변경, 열린 파일 취소와 재시작을 포함해 5개 설정의 100상태를 비교했다. [파일 수별 시간·할당량과 SQLite 복원 결과](verification/2026-11-30/windows-scan-budget.json)

Windows 저장 이력 복원은 공개판과 Rust 후보를 x64·ARM64에서 각각 같은 SQLite 파일로 교대로 열었다. 세 인코딩과 현재·미래 스키마의 48개 공급자 사례에서 행, 목록 공유, 오류가 일치했다. 세션 500개·첨부 4,000개를 읽을 때 중앙값은 x64 4.67→3.85ms, ARM64 9.47→8.23ms였고, 관리 힙 할당은 양쪽 모두 1,251,056→668,360바이트였다. 첨부가 없을 때 x64는 1.315→1.355ms로 늘었다. 별도 검토는 실제 연결 624회에서 두 SELECT 사이의 커밋과 롤백도 확인했다. [측정 및 실행 식별자](verification/2026-11-30/windows-stored-sessions.json)

Windows 이력 저장은 기존 SQLite 트랜잭션에서 세션·프로젝트·첨부 UPSERT를 순서대로 실행한다. Apple Silicon의 실제 .NET 도메인과 SQLite에서 Codex 세션 1,500개와 첨부 1,500개를 갱신하는 중앙값이 공개판 99.78ms에서 최종 후보 7.35ms로 줄었다. 관리 힙 할당은 7,355,408→61,528바이트였다. 독립 검토에서 네 빌드별 120회, 각 42개의 실패·롤백, 실제 두 프로세스 간 동시 쓰기 24쌍을 비교했다. 두 Windows 아키텍처의 로더와 패키지 결과는 별도 CI에서 확인한다. [저장 원자성·측정·검증 범위](verification/2026-11-30/windows-session-writes-local.json)

Apple Silicon에서 통합 앱의 ZIP·DMG를 각각 임시 위치에 설치해 두 아키텍처 슬라이스와 서명, 위젯, 재시작 도우미, 설치본 CLI를 확인했다. 같은 격리 프로필에서 공개판→후보→공개판으로 실행하자 사용량 누적값이 100→125→133으로 이어졌다. 백업 복원 뒤 재수집한 세 행의 ID와 값이 롤백 결과와 같았고, 각 단계의 SQLite 무결성 검사도 통과했다. [설치 파일 크기·해시와 롤백 기록](verification/2026-11-30/macos-install-572171a4.json)

Windows 사용량 보정 기록은 동일 이벤트의 명시적 보정을 원래 순서대로 저장하고, 저장 중 손상 행을 고칠 때만 ID와 관측 시각으로 중복을 찾는다. 실제 SQLite에서 공개판·직전·후보 각각 66단계, 부분 사용량 조회 1,320회, 트리거 순서를 비교했다. Apple Silicon상의 .NET에서 손상 행 1,800개를 다시 병합한 중앙값은 공개판 46.11ms, 최종 후보 30.87ms였다. 단순 병합의 효과는 입력 크기와 보정 빈도에 따라 달랐다. [실험 입력과 측정 범위](verification/2026-11-30/windows-history-repair-marks.json)

Windows x64·ARM64에서 세션 쓰기가 실제 사용 중인 SQLite 3.53.4를 식별했다. 서로 다른 모듈 주소 3개를 거부했고, 21개 저장·롤백 사례에서 공개판 및 관리형 대조군과 같았다. Codex 세션 1,500개·첨부 1,500개를 다시 병합하는 중앙값은 x64 143.33→11.35ms, ARM64 134.50→10.90ms였고, 양쪽 모두 관리 힙 할당이 7,378,752→60,888바이트로 줄었다. [후보 SHA·원본 CI 산출물과 나머지 측정](verification/2026-11-30/windows-session-writes-native.json)

Windows 모델별 사용량 행을 Apple Silicon에서 실제 .NET 제품 코드와 Rust 라이브러리로 비교했다. 독립 검토에서 공개판과 비교한 2,548개 호출의 모델 순서·토큰·비용·예외가 일치했다. 18만 행에 모델 9만 종이 있는 사례에서 호출당 할당량은 직전 구현 95.66MB, 첫 Rust 후보 17.03MB, 최종 후보 27.39MB였다. 결과 해제와 강제 GC 뒤 관리 힙 증가량은 각각 1.17MB, 23.07MB, 2.21MB였다. [정확도·경계 사례·실행 시간과 메모리 원자료 식별자](verification/2026-12-01/windows-model-usage-rows-local.json)
