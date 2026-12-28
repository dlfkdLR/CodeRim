# CodeRim Rust 릴레이

[기존 릴레이](../../../MobileRelay/)와 함께 검증할 v1 교체 후보이다. 공개 주소와 운영 저장소를 변경하지 않는다. [시험 설정](wrangler.toml)은 별도 이름 `coderim-relay-rust-preview`를 쓰며 외부 경로와 미리 보기 URL이 없다. APNs 시험 설정의 앱 ID는 `dev.coderim.CodeRim.RustPreview.Mobile`이다. [개발용 iPhone 빌드](../../apple/README.md)와 일치하는지 확인한 후 Wasm이 만든 `apns-topic`을 검증한다. APNs 환경은 `sandbox`이고 키가 없으면 기기 연결과 전경 조회만 동작한다.

| 구성 | 담당 범위 |
| --- | --- |
| [API](src/router.rs) · [연결](src/pairing.rs) | 계정, 역할, 5분 QR, 승인과 재시도, 기기 해제와 계정 삭제 |
| [모델](src/model.rs) · [선택](src/picker.rs) · [컴퓨터](src/account.rs) | 허용 필드 재구성, 온라인 판단, 만료된 한도, 기기별 선택, v1 페이지와 v2 단축 목록, 중복 게시 방지 |
| [저장](src/store.rs) · [예산](src/budget.rs) | v1 SQL, 사용량 선반영, 읽기·쓰기·요청 한도, UTC 일자 전환, 혼잡 시 등록 중단 |
| [등록](src/activities.rs) · [전송](src/delivery.rs) | 휴대전화별 시작·갱신·종료, 수동 중지, 토큰 변경, 재시도, 다음 예약 시각 |
| [명령](src/bridge.rs) · [Wasm](src/wasm.rs) | HTTP 검사와 APNs 요청 구성, 메모리 경계, 호스트 호출 |
| [Worker](worker/) | Fetch 스트림, Durable Object SQL·트랜잭션과 알람, 타이머, 비동기 큐, ICU 정렬, 플랫폼 암호 연산과 APNs 네트워크 |

상태 변경을 동기 SQL 트랜잭션 안에서 끝낸 뒤에만 폴링 대기자를 깨우거나 푸시를 보낸다. 각 푸시 결과는 별도 트랜잭션에서 현재 토큰과 대조한다. 대기 중 세션이 사라지면 뒤늦은 성공으로 지운 내용을 복원하지 않는다. HTTP 본문으로 Wasm 명령이나 SQL을 지정할 수 없다. 어댑터와 검사용 프로세스 사이의 파이프에는 합성 입력만 넣는다.

## 재현 방법

저장소 루트에서 실행한다. Python 3.10 이상, Node 24 이상, Rust의 `wasm32-unknown-unknown` 표준 라이브러리와 잠금 파일에 해당하는 Cargo 패키지가 필요하다. 검사기는 Cargo를 오프라인으로 실행한다. 전용 출력 폴더는 검사 통과 후에만 생성하며 기존 폴더를 덮어쓰지 않는다.

```sh
cd rust
cargo test --locked -p coderim-relay
cargo clippy --locked --all-targets -p coderim-relay -- -D warnings
cargo clippy --locked --target wasm32-unknown-unknown -p coderim-relay -- -D warnings
python3 -B apps/relay/verify.py --output ../.build/rust-rewrite/relay/portable
cd ../.build/rust-rewrite/relay/portable
shasum -a 256 -c SHA256SUMS
```

기본 검사는 [기존 코드로 만든 합성 입력](test/clients/)을 재생한다. Swift와 .NET까지 다시 실행할 때는 macOS에서 Swift 컴파일러와 .NET 10 SDK를 사용한다. 아래 경로 대신 격리된 빌드의 `CodeRim.Core.dll`과 `CodeRim.UsageCore.dll`이 있는 폴더를 전달할 수도 있다.

```sh
dotnet build Windows/src/CodeRim.Core/CodeRim.Core.csproj -c Release
python3 -B rust/apps/relay/verify.py \
  --windows-core Windows/src/CodeRim.Core/bin/Release/net10.0 \
  --output .build/rust-rewrite/relay/native
```

Swift 검사는 기존 `MobileConnectionStore.snapshot` 함수 본문과 `AgentSession`, `MobileModels`, `MobileRelayClient` 등 실제 소스에서 필요한 형식과 코드를 빌드한다. 앱 전역 객체를 시작하지 않는다. UTC에서 Foundation이 쓰는 시간대 이름은 GMT이므로 합성 입력의 UTC 이름만 같은 시각의 Foundation 표기로 맞춘다. Windows 검사는 기존 어셈블리의 `MobileSnapshotBuilder`, QR 생성, 응답 레코드를 사용한다. 두 검사 모두 2026-01-15 12:00 UTC의 [Mac](../../compat/baseline/macos/snapshot.json)과 [Windows](../../compat/baseline/windows/snapshot.json) 데이터를 사용한다.

## 2026-12-28 로컬 실행 결과

macOS arm64에서 Rust, Node 26, Swift, 격리한 .NET 10 SDK로 검사했다. [교차 검사](test/matrix.test.mjs)는 실제 Rust 데스크톱과 iPhone 클라이언트의 요청을 메모리의 Fetch 처리기로 보낸다. 구형 클라이언트는 Swift와 .NET에서 본문을 생성하고 응답을 해석한다. 기기 연결, 제목 공유 기본값·허용·철회, 화면 변경과 오래된 요청, 필터, 오프라인 전환, 세션 및 계정 삭제를 매번 확인했다.

| 데스크톱 | 구 iPhone · 구 릴레이 | 구 iPhone · Rust 릴레이 | Rust iPhone · 구 릴레이 | Rust iPhone · Rust 릴레이 |
| --- | --- | --- | --- | --- |
| 구 Mac | 통과 | 통과 | 통과 | 통과 |
| Rust Mac | 통과 | 통과 | 통과 | 통과 |
| 구 Windows | 통과 | 통과 | 통과 | 통과 |
| Rust Windows | 통과 | 통과 | 통과 | 통과 |

- Rust 단위 검사 10개, 호스트 및 Wasm Clippy 검사를 통과했다.
- [기존 Node 검사](../../../MobileRelay/test/) 100개를 기존 코드와 Rust Wasm에 각각 변경 없이 실행해 양쪽 모두 통과했다. 재시작을 거친 예산, 요청 거절, 알람 실패와 복구, 푸시 미설정·실패·정지·재시도가 포함된다.
- 추가 검사 34개를 통과했다. 교차 조합 16개, 양쪽 OS의 게시물 대조 2개, SQLite 변환·복구 및 지연된 게시·푸시 처리 14개, Worker 진입점과 APNs 환경 분리 2개이다.
- 격리 후보 `.build/rust-rewrite/relay/presence-3`의 파일 12개를 SHA-256으로 확인했다. 외부 패키지 26개의 고지를 포함한다. Wasm은 1,169,950바이트이고 gzip으로 363,320바이트이다. Wasm의 SHA-256은 `0ccd6b959f3fcaf6b7060d6bf144f0b26654261f28929da034f26cd6016b3968`이다. 다른 빌드에는 해당 출력의 `SHA256SUMS`를 사용한다.

## 게시 순서와 온라인 판정

- 기기별 `generatedAt`이 마지막 수신본보다 과거이면 `superseded` 응답으로 알리고 내용·온라인 시각·예약 작업을 유지한다. Rust 송신자는 이를 게시 성공으로 표시하지 않는다. v1의 초 단위 시각이 같을 때는 기존처럼 도착 순서를 따른다. 한 서비스나 제목만 지워도 이전 Live Activity 캐시와 늦게 온 전송 확인을 무효화한다.
- 변경 없는 구 클라이언트의 온라인 시각은 메모리에만 둔다. 재기동 직후에는 마지막 영속 시각을 기준으로 보이므로 다음 게시까지 일시적으로 오프라인일 수 있다. 새 클라이언트가 `durablePresence: true`를 보내면 서버가 지정한 5·10·30분 간격에 맞춰 기기 행을 한 번 갱신한다. 간격보다 일찍 온 동일 내용은 기록하지 않는다. 버전 증가와 변경 푸시를 발생시키지 않으며 구 릴레이도 추가 필드를 허용한다.
- 창을 닫거나 일반 종료할 때는 동기화를 시작하지 않는다. 공유 범위 변경 후 전송 확인 전에 종료하면 기존 요청이 끝난 뒤 세션·제목을 제외한 현재 목록을 한 번 전송한다. 연결 해제는 서버 삭제 요청으로 처리한다. 오프라인이면 원격 삭제 성공을 보장할 수 없으므로 iPhone에서 직접 제거해야 한다.

## 저장소 변환과 복구

1. [기존 스키마](src/schema.sql)의 테이블과 인덱스를 보존한다. [복구 검사](test/rollback.test.mjs)는 기존 릴레이가 채운 별도 SQLite 파일을 닫고 Rust에서 다시 연다. 열자마자 스키마와 모든 논리 행이 같은지 확인한다. 반대 방향도 확인한다.
2. 미사용 승인 자료는 승인된 QR 소지자의 폴링 시점에만 예전 평문 필드를 인증된 봉투로 변환한다. 잘못된 QR로는 쓰지 않는다. 기존 서버로 되돌려도 승인·세션·기기 ID·유효기간이 유지된다. 첫 게시 또는 만료 때 보류 자료를 제거한다.
3. 승인, 첫 게시, 계정 삭제 중 쓰기 실패를 주입했다. 트랜잭션 전후의 계정 데이터와 무결성을 확인하고 구형 서버로 재개했다. 삭제가 성공한 계정과 수동 정지한 활동이 복구 중 되살아나지 않는 것도 확인했다.
4. 제목 공유 해제, 데스크톱 연결 해제, iPhone에서 기기 삭제 시 저장된 실시간 현황의 제목은 즉시 지워진다. 전송 중이던 푸시의 응답이 뒤늦게 도착해도 제목이 복원되지 않는지 확인했다.
5. 실제 전환 전에는 격리된 Worker에서만 패키지의 체크섬과 설정을 확인한다. 운영 Pages 진입점, `RELAY` 바인딩, `RelayObject` 클래스와 `relay` 객체명, v1 마이그레이션, 무료 플랜을 유지한다. 시험용 키와 운영 키를 분리하고 한 시점에 한 릴레이만 푸시를 보낸다. 전환 오류가 나면 이전 Worker 버전과 기존 바인딩으로 복귀한다. 삭제된 계정이 돌아올 수 있는 전체 DB 복원은 자동으로 실행하지 않는다.

[Worker 검사](test/worker.test.mjs)는 Node에 SQLite 커서와 알람을 제공하는 호스트 대역을 사용한다. APNs는 시험 키로 서명하고 가짜 전송기로 검증했다. 실제 Cloudflare 런타임, 배포, Pages 경로, 운영 DB, iPhone 카메라와 실기기 푸시는 미검증이다.
