# 수집 재개와 이전 검증

2026-12-28에 macOS arm64에서 Swift 2.1.41 수집기와 Rust 데스크톱을 같은 합성 로그에 실행했다. 시간대는 UTC, 기준 시각은 2026-01-15 12시, 주 시작은 월요일이다. Windows 동작은 C# 스키마 2의 합성 DB와 Windows 수집 규칙으로 검사했다. Windows 설치본이나 실제 사용자의 기록, 계정, 인증 저장소에는 접근하지 않았다.

## 스키마 3과 복구 검사

2026-12-28 10시 38분 UTC에 macOS arm64에서 [이전과 저장소 검사 114건](verification/v3-recovery.log)이 통과했다. 이전 35건과 저장소 79건에서 실패와 생략은 없었다. 두 패키지의 전체 대상 Clippy와 변경 파일의 포맷 검사도 통과했다. Mac과 Windows 입력은 각각 Swift 18, C# 2 스키마로 만든 임시 DB다. Windows에서 직접 실행한 결과는 이 수치에 포함되지 않는다.

| 합성 조건 | 적용한 기준 |
|---|---|
| [기록 변동 없는 새로고침](tests/recovery_v3.rs) | 파일 수와 읽기 오류 수, 읽은 위치, 대화가 없던 파일의 교체와 재검사는 쓰기 충돌 번호만 갱신한다. 자동 복귀를 허용한다. |
| [동일 누적값을 담은 회전 로그](tests/precision.rs) | 기존 105개 또는 135개와 정확히 일치하고 임시 불확실성이 같은 트랜잭션에서 해소되면 기록 변경 번호를 유지한다. 같은 묶음에 새 오류 근거가 남으면 복귀를 막는다. |
| [대화가 추가되거나 삭제된 경우](../storage/tests/activation_activity.rs) | 토큰 합계가 같아도 도구 호출과 응답 통계는 기록에 포함한다. 여러 프로필이 한 파일을 공유하면 각 프로필을 갱신할 때 해당 통계만 교체한다. Claude는 삭제한 응답에 속한 도구와 모델도 제외한다. |
| [중단된 되돌리기와 사본 보관](src/recovery.rs) | 설정을 반영하기 전과 완료 기록 직전에 활성 폴더와 사본을 다시 검사한다. 변경된 DB나 새 SQLite 저널이 있으면 중단한다. 읽기 전용 복구는 만료 전 미완료 사본의 검증된 별도 복사본에서만 수행한다. 미완료 사본은 보관 기간이 지나도 완료 확인 전에는 정리하지 않는다. |

## 스키마 2 당시의 검증 결과

Rust 검사 97건과 Swift 대조 7건이 통과했다. Rust 검사에는 도메인 12건, 수집 20건, 저장소 31건, 이전 28건, 공통 입력 대조 5건, 런타임의 OS 전환 1건이 포함된다. 변경 패키지 5개의 전체 대상 Clippy와 변경한 Rust 파일의 포맷 확인도 통과했다.

| 확인한 경계 | 수정 전 재현 | 수정 후 확인 |
|---|---|---|
| OS별 이벤트 키와 삭제 이력 | Mac 이력을 Windows 규칙으로 다시 읽으면 Codex 1,577개가 3,154개로 늘었다. 삭제한 Claude 메시지의 뒷조각만 읽으면 324개가 1,629개가 됐다. | 다른 규칙을 사용한 재수집은 로그를 읽기 전에 중단한다. 기존 합계는 조회할 수 있다. 최초 수집, 재시작, 삭제와 다른 연결에서의 재시도에도 같은 규칙을 적용한다. |
| Swift 시각과 기간 | 이전한 마지막 시각이 .123900초일 때 .123950초의 후속 30개가 사라졌다. 자정 직전 .999900초의 105개가 다음 날에 들어갔다. | 증분 합계 135개가 같은 원본을 처음부터 읽은 Swift 결과와 같다. 자정 경계에서 오늘은 0개이고 어제는 105개다. 이전 보고서와 별도로 원본 초 단위 값으로 기간 합계를 검산한다. |
| 불완전한 누적값 | 부분 판정이 사라지거나 캐시 읽기 30개, 쓰기 100개, 입력 100개의 누적 최고치가 전체 이전을 막았다. | 부분 근거가 카운터에만 남아도 현재 기간과 전체 이력에 반영한다. 부분 누적값은 항목별 최고치를 보존한다. 실제 과금 이벤트의 잘못된 분할은 거부한다. |
| 이전 직후 가격 보정 | 쓰기량이 빠진 gpt-5.6 사용량에 같은 누적의 세부 정보가 추가돼도 모델의 추정 비용이 비었다. | 105개 한 건을 유지하며 쓰기 10개를 보강한다. 계산 가능한 추정액은 0.000402달러다. 분석 재처리가 지정된 파일은 처음부터 다시 읽고, 중단되면 마지막 커밋에서 이어 간다. |
| Windows 프로젝트 | 이전 전후에 같은 세션과 폴더가 두 프로젝트로 갈라졌다. | 원본 project-key.bin을 두 저장소에 각각 보존한다. 같은 경로로 새 사용량을 더한 뒤에도 한 프로젝트, 한 세션, 합계 1,305개다. 키의 변경과 누락 상태의 변경도 활성화 전에 감지한다. |
| 되돌리기 | 첫 검증이 0개를 변경해도 커서 갱신 때문에 복귀할 수 없었다. | 첫 검증 뒤에는 되돌릴 수 있다. 토큰 변화가 없는 비용 보정, 새 삭제 표식, 이미지, 데이터 세대 변경, 같은 개정 번호의 DB 교체는 되돌리기를 차단한다. |

[실제 Swift 대조](tests/compare_swift.py)는 매 사례마다 임시 홈과 새 DB를 사용한다. [정밀도·복구 검사](tests/precision.rs)는 같은 Swift 수집기가 남긴 고정 체크포인트와 이벤트로 다른 OS에서도 재현 가능하다. [원본별 식별 규칙 검사](tests/identities.rs)와 [저장소 재시작 검사](../storage/tests/identity.rs)는 프로필을 변경해 재수집할 때의 중복과 재유입을 검사한다.

## 저장 형식과 제한

- 내부 SQLite 스키마는 [3](../storage/src/history_v3.sql)이다. 첫 쓰기 연결에서 Rust 스키마 1은 [2](../storage/src/history_v2.sql)를 거쳐, 2는 바로 3으로 변환한다. 이 과정은 한 트랜잭션에서 진행한다. 실패하면 열과 버전을 함께 되돌린다. [원본 연결 정보](../storage/src/origins.sql)가 없는 이전 기록은 원본을 추정해 덮어쓰지 않는다. [대화 통계](../storage/src/conversation.sql)와 원본 검사 수가 없는 1·2·3 파일도 읽기 전용으로 열 수 있다. 읽기 전용 연결은 스키마와 저장소 식별자를 만들지 않는다. 동반 CLI·위젯의 공개 JSON 스키마는 계속 1이다.
- 변환한 DB에는 원본의 OS 규칙을 저장한다. 새 DB에서는 최초로 커밋된 수집 묶음이 규칙을 정한다. 이전 Rust DB는 원본 정보와 기존 이벤트·삭제 ID에 근거해 규칙을 복원한다. 키 형식을 판별할 수 없거나 섞여 있으면 조회만 허용한다. 식별에 쓰는 원본 키가 처음부터 없으면 과거 프로젝트와 새 경로의 동일성을 증명할 수 없다.
- Swift 원본은 초를 부동소수점으로 저장했다. 동일한 원본 값으로 왕복되는 마이크로초를 우선 복원하고, 그 외 값은 저장된 초의 소수부를 나노초 단위로 변환한다. 원본이 이미 구별하지 못했던 두 시각은 복원할 수 없다. Rust가 새로 읽는 행은 밀리초와 잔여 나노초를 함께 보관한다.
- [활성화 기록](src/lib.rs)의 형식 2는 공급자마다 임의의 활성화 ID, 삭제 세대, 마지막 기록 변경 번호를 대조한다. 일반 개정 번호는 쓰기 충돌을 확인하기 위해 커서 갱신 때도 증가한다. 형식 1 기록은 기존의 보수적인 개정 번호 검사를 유지한다. 이 파일에는 사용량·프로젝트명·키를 저장하지 않는다.
- Windows 키는 [기존 C# 코드](../../../Windows/src/CodeRim.Windows/ViewModels/DashboardStore.cs)의 32바이트 프로젝트 가명화 키다. 원본의 키 파일이 존재하지만 규격이 맞지 않으면 변환을 거부한다. 원본의 계정 자격 증명은 이 경로로 옮기지 않는다.

## 재현 방법

저장소 루트에서 다음 명령을 사용한다. 마지막 검사는 [기존 Swift 기준 실행 파일](../../compat/baseline/macos/README.md)이 있는 Mac에서 실행한다.

```sh
export CARGO_BUILD_JOBS=2
(cd rust && cargo test --locked --offline -p coderim-domain -p coderim-ingest -p coderim-storage -p coderim-migration -- --test-threads=2)
(cd rust && cargo test --locked --offline -p coderim-compat --test macos_ingest --test shared_ingest)
(cd rust && cargo test --locked --offline -p coderim-runtime --lib history::identity_tests)
(cd rust && cargo clippy --locked --offline -p coderim-domain -p coderim-ingest -p coderim-storage -p coderim-migration -p coderim-runtime --all-targets -- -D warnings)
(cd rust && cargo build --locked --offline -p coderim-desktop)
python3 -B rust/crates/migration/tests/compare_swift.py \
  --swift .build/rust-rewrite/mac-baseline/mac-baseline \
  --desktop rust/target/debug/coderim-desktop
```

## 성능 재검사

이전 보강을 마친 Rust 스키마 1 실행 파일과 스키마 2 실행 파일을 [동일한 입력 생성기](../ingest/benchmarks/paired.py)로 각각 8회 측정했다. 한 번에 한 프로세스를 실행하고 매번 순서를 바꿨다. 표는 중앙값이다. [원시 표본](../ingest/benchmarks/macos-arm64-history-v2.json)에는 실행 파일과 합성 로그의 SHA-256, 각 회차의 처리량과 시간이 있다.

| 이벤트 | 저장소 | 최초 수집 ms | 변경 없음 ms | 한 줄 추가 ms | 최대 RSS MiB |
|---:|---|---:|---:|---:|---:|
| 10,000 | v1 | 72.386 | 0.052 | 6.235 | 10.188 |
| 10,000 | v2 | 66.316 | 0.057 | 6.460 | 11.031 |
| 100,000 | v1 | 2,536.667 | 0.103 | 97.195 | 19.984 |
| 100,000 | v2 | 2,071.618 | 0.082 | 83.483 | 21.086 |

기본 커밋 단위를 1,024행에서 2,048행으로 올렸다. 긴 파일의 반복 동기화를 줄이면서 기존처럼 행 사이에서 8 MiB 경계를 확인하고 개별 행은 1 MiB로 제한한다. 새 DB의 최대 RSS 중앙값은 10만 건에서 약 1.10 MiB 높았고, 1만 건 한 줄 추가는 0.225 ms 더 걸렸다. 비교 중 다른 빌드 부하를 통제하지 못해 시간 차이를 보장값으로 사용하지 않는다. 두 실행 파일 모두 변경 없는 재검사에서 로그 읽기가 0 B였다. 한 줄 추가 시 기존 2,821,263 B 또는 28,611,267 B를 검증하고 새 285 B 또는 289 B만 파싱했다.

```sh
(cd rust && CARGO_BUILD_JOBS=2 cargo build --locked --offline --release -p coderim-storage --example collect)
python3 -B rust/crates/ingest/benchmarks/paired.py rust/target/release/examples/collect --runs 8
```

이전 실행 파일을 보존했다면 마지막 명령에 `--prior`와 해당 경로를 추가한다.
