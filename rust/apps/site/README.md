# Rust 시험판 사이트

[한국어 안내](../../../website/preview.html) · [English guide](../../../website/preview-en.html) · [설치와 복구](../../../docs/ko/rust-preview.md) · [최종 묶음](../../compat/PACKAGES.md)

[생성기](src/main.rs)가 데스크톱과 같은 버전·서비스 목록, [연결 입력 항목](../../crates/contracts/resources/connection-fields.json)과 [문구](resources/copy.json)를 읽는다. [템플릿](resources/page.html)으로 한영 안내와 [기계 판독용 목록](../../../website/preview-providers.json)을 생성한다. 생성물을 직접 고치면 다음 검사에서 차이를 보고한다. 기존 홈페이지, 정식 버전 다운로드와 서비스 안내는 계속 사용할 수 있다.

## 내용 변경과 검사

저장소 루트에서 Rust 도구 체인과 Python 3을 사용한다. 브라우저 검사는 Chrome 계열 브라우저가 필요하다. 내용이 바뀌었을 때만 첫 명령을 실행한다.

```sh
(cd rust && cargo run --locked -p coderim-site -- --write)
(cd rust && cargo run --locked -p coderim-site -- --check && cargo test --locked -p coderim-site)
python3 -B website/scripts/sync-providers.py --check
python3 -B website/scripts/test-language.py
```

두 HTML 페이지에는 언어, CLI·복구 명령, 70개 서비스, 3개 유료 요청 주의 표시가 포함된다. 스크립트를 꺼도 목록과 언어 전환 링크를 읽을 수 있다. [브라우저 코드](../../../website/preview.js)는 화면 언어를 바꿀 때 검색어와 선택한 필터를 유지한다. 검색어를 서버로 보내지 않는다.

## 배포 전 로컬 조립

웹용 Rust 대상이 설치되어 있어야 한다. 일반 빌드 디렉터리에서 실행하는 예다. `CARGO_TARGET_DIR`을 따로 지정했다면 Wasm 입력 경로도 그에 맞춘다.

```sh
mkdir -p .build/rust-rewrite
out="$(mktemp -d "$PWD/.build/rust-rewrite/site-XXXXXX")/public"
(
  cd rust &&
  cargo build --locked -p coderim-site --lib --release --target wasm32-unknown-unknown &&
  cargo run --locked -p coderim-site -- --bundle "$out" target/wasm32-unknown-unknown/release/coderim_site.wasm
)
python3 -B website/scripts/test-language.py --site "$out" --require-wasm
```

`--bundle`은 비어 있는 새 경로를 만든다. 실패한 출력은 재사용하지 않는다. 정적 리소스와 [Rust 검색 모듈](src/lib.rs)을 함께 복사하며, 이 경로는 `packages.py --site`의 입력으로 쓴다. 브라우저가 Wasm을 불러올 수 없으면 로컬 JavaScript 검색을 사용한다. 묶음 검사는 실제 Wasm 실행이 확인돼야 통과한다. 운영 사이트 배포는 별도 작업이다.
