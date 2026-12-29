# R1 작업 감시·재집계와 R6 작업 복귀·설정

[계획](../activity.md) · [기능별 판정](../coverage.md) · [실환경 확인](../verification.md#r8)

2026년 12월 28일 UTC에 macOS 27.3.1 arm64, Swift 6.4.4와 Rust 1.100.1로 확인했다. 서비스 계정과 원본 작업 폴더에는 접근하지 않았다. 사용자 홈과 감시 입력은 임시 폴더에 만들었다. 알림과 포커스 검사는 합성 요청과 응답까지 확인했다.

## 수정 전에 고정한 입력

변경 전 작업본의 임시 사본에 [Claude 등록·메시지 검사](../../../../rust/crates/runtime/src/activity/claude_regression.rs)와 [진단 재집계 검사](../../../../rust/apps/desktop/src/engine/tests/rebuild.rs)의 최초 재현 조건을 넣었다. 아래 세 검사가 실패했다. 이전의 [실측 자료](../../migration-full-rust-review/observations.json)와 [진단 재현 절차](../../macOS-recheck/features/probes/monitoring.rs)는 그대로 두었다.

| 입력 | 변경 전 | 변경 후 |
|---|---|---|
| 3초 전 등록이 작업 중·입력 대기·상태 없음, 각각 0.4초 전과 9초 전 종료 | 실행·실행, 대기·대기, 완료·완료. 제목은 모두 `qa-3d` | 완료·실행, 완료·대기, 완료·완료. 여섯 제목 모두 `Project review` |
| 일반 입력, 문자열 중단, 첫 블록 중단, 뒤 블록 중단, 유지보수 문구 | 실행·중단·실행·실행·중단 | 실행·중단·중단·중단·실행 |
| Codex·Claude에서 각각 수집 끄기 → 진단 → 다시 집계 | 두 서비스 모두 실행할 수 없는 버튼을 표시하고 지연 명령에 안내가 없었다. | 상세와 진단에 수집 상태와 이유가 보인다. 진단에서 설정을 열어 명시적으로 수집을 켠 다음 한 번만 제출했다. 각 1개 이벤트, 1,200·200토큰을 확인했다. |

## 작업 상태와 알림

[Claude 감시](../../../../rust/crates/runtime/src/activity/claude.rs)는 등록된 PID의 생존·시작 시각을 확인하고 같은 세션은 최근에 시작한 프로세스를 선택한다. [로그 판독](../../../../rust/crates/runtime/src/activity/claude/transcript.rs)은 활성 부모의 파일에 한해 1회 최대 2 MiB씩 읽고 1 MiB를 넘는 줄은 건너뛴다. 파일 식별자와 읽은 위치의 지문을 확인한 다음 위치를 갱신한다. 완성되지 않은 줄은 다음 검사에서 다시 읽는다. 사용자 지정 제목, 자동 제목, 등록 이름, 표시 가능한 폴더명 순으로 선택한다.

- **071·074·084** — 같은 시각이나 순서를 확인할 수 없을 때 등록 상태를 유지했다. 다른 턴, 보조 대화, 큐, 도구·생각 블록, 중단과 `continued-in`을 구별했다. 종료와 다음 시작이 한 번에 들어와도 이전 종료 이벤트와 현재 실행 상태가 각각 남았다. 실행→대기→종료에서 알림은 한 번이다. 중단, 처음 본 과거 종료, 뒤로 읽어 찾은 종료, 교체·축소, 재검사에서는 중복 알림이 없었다.
- **072·083** — [작업 복귀·파일 신호 검사](../../../../rust/apps/desktop/src/engine/tests/session_jumps.rs)에서 Codex 8 KiB 출력 80건을 넣고 중간 검사 뒤 완료와 재검사를 확인했다. 한 실행에서 수동은 세 번 모두 파일 신호가 왔고 관찰 시간은 213·225·206 ms였다. 자동은 세 번 중 두 번 신호가 왔고 219·509·204 ms였다. 이 세 번은 실제 파일 감시와 타이머로 측정했다. 마지막 중복 검사만 별도로 예약했다. Mac의 주기 검사는 2초다. Claude에서는 파일 신호를 버리고 검사 시점만 앞당겨 네 번 호출했다. 엔진이 결과를 받은 시간은 각각 19.5·3.7·33.8·13.8 ms였다. 노치, 계정 전환 경고와 휴대폰 미리보기의 실행·유휴 상태가 일치했다. 이 값에 OS 배너 전달 시간은 포함되지 않는다.
- **073·074** — 원격 작업은 별도 미상 상태로 유지한다. 부모가 실행 중일 때만 최근 기록과 메타데이터가 있는 미완료 자식을 표시한다. 동시에 시작한 자식 두 개의 순서, 자식 종료와 재시작, 부모 대기·종료, 일반 세션의 고아·중첩 그룹, 합계와 자식 수를 확인했다. 이동 대상이 없는 Claude 자식에는 버튼을 만들지 않는다. 세션명 숨김·화면 공유·계정 전환·삭제·해제 시 판독 위치, 제목, 이동 대상을 비운다.
- **076–079** — [기본 동작 확인](../../../../rust/platform/macos/src/native/focus.rs)과 [터미널 탭 선택](../../../../rust/platform/macos/src/native/focus/tab.rs)을 분리했다. Terminal과 iTerm2는 유일한 TTY, Ghostty는 유일한 작업 디렉터리를 검사한다. 선택 응답과 450 ms 뒤 소유자·전면 앱을 확인한다. 앱만 열림, 자동화 거절, 후보 중복, 대상 종료와 일반 실패를 구분한다. 사용량 화면에도 다시 시도와 사용량 보기 동작이 남는다. Codex는 링크 요청 접수까지만 안내하고 OpenCode는 일반 사용량을 연다. 소유자·계정·공유·세션명 표시가 바뀐 뒤의 옛 클릭과 응답은 새 이동이나 조회를 발생시키지 않았다. 노치의 5초 펼침과 2초 유예 경계는 R3 모션 검사에서 별도로 다룬다.
- **078·080–082** — [알림 큐 검사](../../../../rust/platform/macos/src/native/notifications/revocation.rs)에서 작업 알림을 철회하고 다시 켠 뒤 늦게 온 승인 응답은 기존 한도 알림만 처리했다. 알림 번호와 이동 번호가 다르면 거부했다. [단계별 경고](../../../../rust/apps/desktop/src/engine/tests/recovery_alerts/thresholds.rs)에서 79→100은 한 번, 79→81→100은 두 번이고 음소거 중 지난 단계의 재발송은 없었다. [회복 검사](../../../../rust/apps/desktop/src/engine/tests/recovery_alerts.rs)에서 신청한 계정·한도의 새 성공으로 한 번만 알렸다. 완료·입력 대기·자식 소리 선택과 중복 방지는 재생 요청 값으로 확인했다.

### Swift 240시점 대조

고정한 [원격 검사 도구](https://github.com/dlfkdLR/CodeRim/blob/ef7b4adc6b0c420a6e26c91df7aa834638ae3d42/Scripts/rust_migration/claude-monitor-poll/check.py)의 Swift 실행부와 필요한 판독 파일만 `git show`로 임시 경로에 추출했다. 임시 홈에서 Swift 기준 실행을 빌드한 뒤 기본 63개, 등록 조합 125개, 제목·자식 52개 입력을 순서대로 실행했다. [입력과 기대값](../../../../rust/crates/runtime/src/activity/claude/fixtures/polls.jsonl)에는 큰 패딩을 치환해 115개를 저장했고 나머지 125개는 [시험 코드](../../../../rust/crates/runtime/src/activity/claude/tests.rs)에서 생성한다.

공통 활동 표시와 행 수가 **240/240** 일치했다. 공통 상태는 실행·대기·유휴 세 가지다. Rust의 미상·완료·중단은 링에서 유휴로 보이며, 완료와 중단의 차이는 위의 별도 회귀 검사로 검증했다. 보이는 부모 220건의 빠른 모드와 자식 10건의 부모 연결·제목을 확인했다. 부모 제목 215건이 Swift와 같았다. 루트 경로 숨김 1건, 빈 이름의 폴더명 대체 2건, 긴 레이블을 160자로 제한한 2건은 기대값을 따로 명시했다. 원격 Swift의 모든 내부 필드와 렌더링까지 같다는 의미는 아니다.

## 재집계와 설정

| 기능 | 확인한 동작 |
|---|---|
| 091·092·098 | [공통 준비 조건](../../../../rust/apps/desktop/src/engine/diagnostics.rs)을 상세·진단·실행부에 적용했다. 꺼짐·일시 중지·삭제·이전·중복 작업은 제출하지 않는다. 대기열 거절·취소·폴더 누락·불완전한 줄에서도 기존 합계가 유지된다. [저장소 검사](../../../../rust/crates/storage/tests/rebuild_activity.rs)는 두 서비스에서 커밋 직전 원본 변경과 취소를 재현했다. 별도 읽기 연결에서도 1,200토큰과 삭제 경계가 유지됐고, 성공한 뒤에만 700토큰으로 바뀌었다. 읽기 전용 재투영은 일시 중지 중에도 가능하다. |
| 003·010·011·015·016·070 | [시작·권한·진단 검사](../../../../rust/apps/desktop/src/engine/tests/activity_settings.rs)는 이전 검토, 새로 시작, Codex 설정과 목록 탐색을 구분하고 재시작 후 빈 목록을 확인한다. 로그인 승인 대기와 OS 알림 상태는 돌아왔을 때 다시 읽는다. 앱의 알림 꺼짐과 OS의 권한 미결정·거절·배너 꺼짐을 구별한다. 승인 요청은 버튼을 누르거나 배너를 보낼 때 일어난다. 노치 숨김은 소리·경고·폰 설정을 보존한다. 로그 폴더, CLI와 위젯 안내가 진단 상단에 있다. 로컬 진단은 최근 128건으로 제한하며 화면 공유 중 기록과 경로 표시를 중지한다. 정보에서 버전·채널·GitHub를 함께 제공한다. |
| 085·092 | [조회 주기 검사](../../../../rust/apps/desktop/src/engine/tests/monitoring.rs)로 8개 주기와 유휴·활성·수동 동작을 확인했다. 한도 조회의 마지막 성공·시도와 다음 예약을 구분하고 수동·일시 중지·유료에는 자동 시각을 약속하지 않는다. 실제 첫·마지막 기록과 수집 확인, 내보내기를 분리한다. 재발행·재시작 뒤에도 수집 확인 후 299·300초는 최신, 301초는 오래됨이다. Claude 상태 줄은 900초까지 최신, 901초부터 오래됨이며 더 이른 리셋을 따른다. |
| 093–096·098 | [이전·복귀 검사](../../../../rust/apps/desktop/src/engine/tests/switch.rs)와 복원 회귀로 원본 유지, 취소, 시험 사용 뒤 재진입, 서비스별 명시적 재개를 확인했다. 일반에는 활성 이력과 진단 진입을 한 줄로 남겼다. 진단에서 서비스 기록을 접고 펼치거나 감시 재개 설정으로 이동한다. 삭제 확인은 서비스, 활성 이력, 보관본 수, 임시 복구 사본 수와 원본 보존 범위를 표시한다. |

## 재실행과 검증 범위

`rust/`에서 별도의 `CARGO_TARGET_DIR`를 사용했다. 동시 작업 중의 해당 실행에서 데스크톱 168건, 런타임 56건과 macOS 35건이 통과했다. 아래 네 런타임 통합 시험은 24건, 저장소 시험은 1건, Claude 공급자 시험은 2건이다. Clippy는 네 패키지에서 경고를 오류로 처리해 통과했다. 전체 수량은 R8 통합 실행의 결과를 따른다.

```sh
cargo test --offline --locked -p coderim-runtime -p coderim-desktop -p coderim-macos --lib --bins --no-fail-fast -- --test-threads=4
cargo test --offline --locked -p coderim-runtime --test source_clock --test refresh --test turn_activity --test input_status
cargo test --offline --locked -p coderim-storage --test rebuild_activity
cargo test --offline --locked -p coderim-providers --lib claude::tests
cargo test --offline --locked -p coderim-desktop session_jumps -- --nocapture
cargo clippy --offline --locked -p coderim-runtime -p coderim-desktop -p coderim-macos -p coderim-storage --all-targets --no-deps -- -D warnings
```

실기 확인에는 실제 알림 권한을 바꿀 수 있는 시험용 Mac과 실행 중인 Terminal·iTerm2·Ghostty 세션이 필요하다. 승인과 거절, 같은 폴더 중복, 닫힌 탭, 자동화 거절, 배너 클릭과 실제 소리, 로그인 항목의 외부 변경, 배포용 업데이트 피드와 실기기 전송은 이번 합성 실행에서 확인하지 않았다. 개인 계정·기존 세션·볼륨·시스템 권한을 변경하지 않았다.
