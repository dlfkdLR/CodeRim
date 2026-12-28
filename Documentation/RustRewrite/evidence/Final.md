# CodeRim 2.1.41-rust.1 인수 보고서

[구현과 환경 판정](../acceptance.md#final) · [진행 현황](../status.md) · [기능·서비스·제안](../coverage.md) · [실행 안내](../../../docs/ko/rust-preview.md) · [빌드와 복구](../../../rust/README.md)

## 최종 판정

**A 구현 완료, B 환경 검증 대기, C 운영 전환 미요청.** M0–M9의 구현 항목 45개가 통과했다. 기능 74개·서비스 70개·제안 15건은 모두 구현과 검사 증거에 연결했다. 환경 검증은 13개 중 M1.5가 통과했고 12개가 남았다. 단계별 조건 총 58개 중 46개 통과다. [단계별 조건](../acceptance.md#final)에 따라 출시 준비 판정은 보류한다.

지금 이 Mac에서 확인할 수 있는 대상은 **CodeRim Preview**다. 아래의 앱이나 Universal ZIP을 사용한다. 기존 2.1.41 설치와 데이터를 유지한 상태에서 합성 입력으로 검사했다. Windows용 두 아키텍처와 iPhone 기기용 출력은 서명 전 단계다. 운영 릴레이·웹·기존 앱의 업데이트 경로를 교체하지 않았다.

**소스**  `rust-rewrite`의 기준 커밋 `6ae4bb7132a7d5af9088530f8f62c4edcefa0f2b`과 미커밋 변경분. 699개 빌드 입력을 포함한 `sourceDigest`는 `83adb8334492366eefc49dd21d941b7d885f1a4a05dd7e12909c4fdb0ec93008`이다. 버전은 `2.1.41-rust.1`, Apple 빌드 번호는 `20141.1`이다.

## 로컬 결과물

경로는 저장소 루트 기준이다. `.build`는 Git에 포함되지 않는다. 패키지를 다른 곳으로 옮기면 로컬 Cask의 DMG 주소가 바뀌므로 [패키지 조립 절차](../../../rust/compat/PACKAGES.md)를 다시 실행한다.

| 대상 | 위치 |
|---|---|
| Mac에서 바로 확인할 앱 | `.build/rust-rewrite/mac-preview-tls93cf8/CodeRim Preview.app` |
| Mac CLI | 위 앱 안의 `Contents/Helpers/coderim-preview` |
| Mac의 합성 입력 화면 | 같은 폴더 안의 `appkit/` 43개와 `screens/` 25개 |
| Windows x64와 ARM64 | `.build/rust-rewrite/windows/review-CricuA/{x64,arm64}/portable/` 안의 `CodeRim.exe`와 `CodeRimCLI.exe` |
| iOS 기기용 앱과 시뮬레이터 결과 | `.build/rust-rewrite/ios-preview-ckdp2oz1/` 아래 `device/`, `PhoneTests.xcresult`, `PhoneUITests.xcresult` |
| 릴레이·웹 | `.build/rust-rewrite/relay/review-CricuA/`와 `.build/rust-rewrite/site-review-CricuA/` |
| 검증 기록과 제품 묶음 | `.build/rust-rewrite/review-CricuA/`의 실행 로그, `source.json`, `packages/manifest.json`과 `packages/SHA256SUMS` |
| 작업 트리 복원 | 같은 검증 폴더의 `CodeRim-2.1.41-rust.1.patch`와 `review.sha256` |

패치는 문서와 새 파일을 포함해 변경된 505개 파일을 담는다. 위 기준 커밋의 별도 복사본에서 `git apply --check` 후 실제 적용하고 변경 파일의 내용·실행 권한과 699개 입력의 해시를 대조했다. 현재 작업 트리에는 변경이 이미 있으므로 패치를 중복 적용하지 않는다. 검증 폴더에서 `shasum -a 256 -c review.sha256`으로 패치·소스 기록·매니페스트·체크섬 파일을 확인하고, `packages/`에서 `shasum -a 256 -c SHA256SUMS`로 각 제품을 확인한다.

## 이번 검사에서 확인한 결과

기준 시각은 2026-12-28 UTC다. 주 에이전트가 보조 에이전트 세 명의 영역별 구현·검토 결과를 통합했다. 환경은 Apple M5, 메모리 16 GiB, macOS 27.3.1 arm64, Xcode 27.3, Rust·Cargo 1.100.1, Python 3.15.3, Node 26.15.1, .NET SDK 10.0.405, PowerShell 7.7.1이다. 최종 입력을 기록한 후 새 Cargo 대상 폴더에서 전체 검사를 실행했다. 표 안의 추가 검사는 일부 사례를 다른 빌드에서 반복하므로 표의 행을 합산하지 않는다.

| 검사 범위 | 통과 결과 | 실행 환경과 한계 |
|---|---|---|
| Rust workspace | 546건 통과, 실패·생략 0건. 포맷·Clippy 경고 승격·Release 빌드 통과, 고정 의존성 255개 대조 | `check.log`의 전체 검사 집계. 별도 카탈로그 추출에 필요한 단일 필터 실행은 제외했다. |
| 데스크톱·분석·이전 | 프로세스 15건. AppKit 4방향, 설정 6개 영역, 키보드·접근성, 한국어와 영문, 화면 보호와 재실행. ZIP으로 같은 15건과 버튼 동작 26회 재검사 | [M3](M3.md), [M4](M4.md), [M5](M5.md). 색인, 정밀도, 동시 읽기, 삭제 도중 종료·복구와 원본 불변 포함 |
| 도구·서비스 | Mac CLI 116건, Windows CLI 7개 시나리오와 DB·CLI 8건. Windows 스크립트 16개, Mac 네이티브 확장 44개와 스크립트 16개 대조 | Mac arm64에서 두 출력 규격을 검사했다. 별도 ZIP 추출본으로 CLI와 서비스도 확인했다. |
| 실제 AppKit과 합성 응답 | 버튼 304회, 서비스 70개, 한도 161개, 정수 46개. CLI 두 형식에서 각각 서비스 68개, 표시값 82개 대조 | [M6](M6.md)의 상세 Codex·Claude 2개와 카탈로그 68개를 합친다. 네트워크 실계정은 0개다. |
| Mac Universal | 호스트 정책 29건, 설치 도구 10건, 위젯 4종·9개 크기 조합·25개 캡처. 별도 앱·ZIP·DMG, Sparkle 2.9.6 시험 서명 및 잘못된 자료 거부, 임시 Cask 설치·링크·제거 통과 | [M8](M8.md). 앱·도우미 2개·호스트 라이브러리·위젯의 arm64와 x86_64 및 로컬 임시 서명을 확인했다. 실행은 arm64에서 했다. |
| Windows | x64·ARM64 각각 portable 77개 파일, 서명 전 MSIX 88개 파일. SDK 재추출과 415·389개 블록 대조, 두 MSVC 대상 Clippy, 설치 정책과 PowerShell 11개 구문 검사 | LLVM-MinGW로 PE 파일을 교차 빌드했다. MSVC 실행 파일·Windows Installer·실제 OS 검사는 별도다. |
| iOS | 새 iPhone 17 Pro 시뮬레이터 iOS 27.3에서 단위 13건·UI 7건, 실패·건너뜀 0건. 기기·시뮬레이터 앱과 실시간 현황 확장 빌드 통과 | `xcresulttool`의 두 결과를 대조했다. 기기용 arm64는 서명 전이며 실제 기기에 설치하지 않았다. |
| 릴레이 | 구버전 100건, 같은 검사로 Rust Wasm 100건, Swift·.NET 클라이언트와 신규 조합·복구 34건 | 격리된 저장소, 합성 데이터와 시험용 전송. 배포·운영 APNs 전송 없음 |
| 문서·사이트 | 스크립트 검사 40건, 별도 패키지 검사 19건, 번역 114쌍·228개 문서·1,940개 로컬 링크·코드 블록 37쌍 | 브라우저에서 안내 경로 162개, 70개 서비스·과금 안내 3개, 언어 전환, 390px의 Wasm·로컬 필터와 360px의 스크립트 없는 화면 확인 |

빌드 중의 중복 실행을 위 통과 수에 더하지 않았다. Mac CLI의 Homebrew 설치 시험에서는 격리 속성을 유지했다. 초기 시험에서 설치된 CLI가 OS에 의해 종료됐다. 최종 Cask는 설치 파일과 링크를 검사하고, 동일 SHA-256의 ZIP 추출본에서 실행 검사를 수행했다. 배포 서명과 공증 후 설치 경로에서의 직접 실행은 M8.2에 남아 있다. macOS의 WiX는 설치 조건 컴파일까지 확인했고 전체 MSI 빌드는 WIX0389와 Windows Installer 부재로 진행하지 못했다.

[구버전 기준](M0.md)의 macOS XCTest는 3,207건 통과, Vision OCR 1건 실패, 15건 생략이었다. 기존 Windows 코드를 이 Mac에서 실행한 Core 재검사는 4,571건 통과, 실패 0건, Windows 전용 49건 생략이었다. 구버전 실패나 생략을 신규 구현의 통과 수에 반영하지 않았다.

## 성능 결과

- [동일 수집 입력과 원시 표본](M2.md)에서 10만 건 최초 수집 중앙값은 Swift 7.741초·Rust 1.152초였고, 프로세스 최대 RSS 중앙값은 152.67·21.53 MiB였다. 변경 없는 재검사의 원본 읽기는 각각 0바이트였다. 한 줄 추가 시 Rust는 이전 구간 28,611,267바이트를 확인하고 새 289바이트를 파싱했다.
- 같은 Mac의 별도 .NET 비교는 10만 건 최초 3.116초·Rust 1.148초였다. 한 줄 추가 뒤 양쪽 DB의 100,001개 이벤트와 토큰 합계가 같았다. Windows 자체에서의 속도를 뜻하지 않는다.
- [한 개 링을 사용하는 패널](M0.md)의 8회 첫 표시 중앙값은 Swift 232ms·Rust 82ms였다. 첫 회에는 Rust 545ms가 Swift 357ms보다 느렸다. 10분씩 5쌍의 인터럽트 깨우기 중앙값은 2,034회와 6회였다. 전체 앱 기동, 실계정·기기 부하와 배터리 수명은 이 측정으로 판단할 수 없다.

## 제품별 파일과 SHA-256

아래 경로는 검증 폴더의 `packages/` 기준이다. 5개 제품의 16개 파일 및 매니페스트까지 체크섬 17건을 확인했다. 설치·실행 환경에 대한 판정은 아래 표와 별개다.

| 파일 | 바이트 | SHA-256 |
|---|---:|---|
| `iOS/CodeRim-Preview-2.1.41-rust.1-iOS-arm64-unsigned.zip` | 2,466,599 | `eb5f1e80f45759d768077242325d182e93813eaceda8936bf39749649faa19f2` |
| `macOS/CodeRim-Preview-2.1.41-rust.1-macOS-universal.dmg` | 25,602,122 | `8691b66501e5f2b42457d9167867dd6e0bb36437bb70df02045fcf442d4e3185` |
| `macOS/CodeRim-Preview-2.1.41-rust.1-macOS-universal.zip` | 21,746,338 | `f651d9fa8454af7ec9c0969301f77b77b33585abe71dbd1ea3e9831d25d5ca99` |
| `macOS/coderim-preview.rb` | 545 | `6493cd3b603cac41d1593713d79b45f1e718e379d7aa110cbf082a39878322c4` |
| `manifest.json` | 9,136 | `b405c597959cf57face0d16f6273fdf6179913d5966b66d705e86031cdc4bf60` |
| `relay/CodeRim-Preview-2.1.41-rust.1-relay-wasm.zip` | 383,646 | `62af6abeb8e43b2baefe474e916e7a490ef36684d9d71301a72f2694f25ed391` |
| `website/CodeRim-Preview-2.1.41-rust.1-website.zip` | 1,999,869 | `6f6b09bc489feeae5f28ad0bccba06d371556154acf91cae62cffa0cd5335328` |
| `windows/arm64/CodeRim-Rust-Windows-2.1.41-rust.1-arm64-preview.msix` | 7,515,452 | `b791b8a1da61ecdb3dab5e49b395d35f8b21a9b9ddf59e7c0e82c97c0c71acf1` |
| `windows/arm64/CodeRim-Rust-Windows-2.1.41-rust.1-arm64-preview.zip` | 7,788,061 | `53632c960dd064ef5ef25c2fb841ab6a7516ae7dedbf61604385a93253c09aa5` |
| `windows/x64/CodeRim-Rust-Windows-2.1.41-rust.1-x64-preview.msix` | 7,965,734 | `51837018ce2ecd457eaae027d6e6a547b05bc7084be8454a2f178ca66b81b04a` |
| `windows/x64/CodeRim-Rust-Windows-2.1.41-rust.1-x64-preview.zip` | 8,262,255 | `25d881cf5869c5994179abb77766a410e8758f0e0d7f88045829f1c0ec87e864` |

## 구현 범위와 의도한 차이

[기능별 결과](../coverage.md#features), [서비스별 연결 경로](../providers.md), [서비스의 실행 환경별 결과](../coverage.md#providers), [제안별 결과](../coverage.md#changes)에서 각 증거로 이동할 수 있다. 서비스는 연결 기능의 세부 목록이므로 기능 수에 더하지 않는다.

- **M0–M3** [호환성 기준](M0.md)과 [작업 공간](M1.md)을 세우고, [수집과 저장](M2.md), [CLI와 이전](M3.md)을 구현했다. CLI는 공개 파일만 읽는다. 원본 로그와 색인만 있는 대화는 집계 기록과 구분한다. Mac과 Windows의 기존 이벤트 키, 이전 시각의 정밀도, 삭제 기준을 유지한다.
- **M4–M5** [상주 화면·알림](M4.md), [계정·기기 사용량·대화와 검색](M5.md)을 분리했다. I1–I6은 표시와 알림의 독립 설정, 출처·시각, 원인별 복구, 경과 대비 사용 속도, 감시 계정 전환 안내, 분석 수치 일치를 다룬다. R1–R3은 중복 알림과 구형 팝오버를 없애고 Ollama 연결을 서비스 설정으로 옮겼다.
- **M6** [70개 서비스](M6.md)는 공통 목록과 Rust 요청·응답 처리, 계정별 갱신 규칙을 사용한다. 실제 연결은 사용자가 지정한 도구 프로필 또는 직접 설정한 연결 수단을 쓴다. 브라우저·편집기에서 로그인 정보를 자동 수집하지 않는다. 서비스별로 기존 로그인 방식과 지원 차이가 있다. 공식 로그인에 필요한 클라이언트 등록 정보와 범위는 [로그인 안내](../../../rust/crates/runtime/SIGNIN.md)를 따른다. 추가 과금 가능성이 있는 Azure OpenAI·Bedrock·Doubao는 명시적인 동의를 받는다.
- **M7** [모바일·위젯·릴레이](M7.md)의 알림, 동기화, 예산과 복구 규칙을 Rust로 옮겼다. R4는 독립 위젯 ID 하나를 지웠을 때 기존 선택 4개 중 3개만 복원되는 것을 확인해 4종을 유지했다. 기존 앱과 시험판 간 WidgetKit의 실제 선택 이전은 미확인이다.
- **M8–M9** [설치·이전과 복구](M8.md), [후속 기능](M9.md)으로 F1 이전 미리보기, F2 화면 공유 모드, F3 신청한 한도의 회복 알림, F4 현지 시각 기준 직전 기간 비교, F5 오프라인 진단을 제공한다. 두 제품을 병행 검증하도록 명령 이름은 `coderim-preview doctor`다.

[실제 프로젝트 구성과 언어 경계](../rust-architecture.md)를 따른다. Rust가 데스크톱의 AppKit·Win32 창, 수집·DB·계정·알림·서비스·진단·모바일 규칙과 웹 검색·릴레이 Wasm을 담당한다. Windows는 네이티브 컨트롤과 GDI·GDI+를 쓴다. Apple의 Swift 코드는 WidgetKit·SwiftUI·ActivityKit·카메라·플랫폼 서비스와 Rust 연결을 담당한다. Worker의 JS는 Cloudflare의 요청·저장·알람·전송을 연결한다. 웹 페이지, OS별 설치 도구, 빌드·호환성 검사와 라이선스 자료를 보존했다. 기존 제품의 소스는 대조·복구를 위해 저장소에 남아 있다. 시험판에서 기존 Swift·.NET 데스크톱을 실행하지 않는다.

## 재현 순서

저장소 루트에서 실행한다. 새 출력 경로를 사용한다. [도구 설정](../../../rust/README.md)과 [플랫폼별 설치 조건](../../../rust/compat/PACKAGES.md)을 먼저 확인한다. 금액·사용량·이전 원본과 프로필은 합성 데이터로 준비한다.

```sh
set -e
(cd rust && cargo test --locked -p xtask real_checkout_matches_the_package_builders_input_scope)
mkdir -p .build/rust-rewrite
review=$(mktemp -d .build/rust-rewrite/review-XXXXXX)
python3 -B rust/compat/packages.py --snapshot "$review/source.json"
(
  export CARGO_TARGET_DIR="$PWD/$review/clean-target" CARGO_BUILD_JOBS=3 RUST_TEST_THREADS=3
  cd rust && cargo run --locked -p xtask -- check
)
for suite in docs_validation rust_validation ci_source_mtimes ci_apple_changes ci_required_result ci_windows_changes
do
  python3 -B "Tests/Scripts/${suite}_tests.py" || exit 1
done
python3 -B -m unittest rust.compat.test_packages
python3 -B rust/apple/Mac/test_candidate.py
python3 -B rust/apple/macos.py --test-homebrew
python3 -B rust/apple/ios.py
```

1. [Mac과 iPhone 빌드](../../../rust/apple/README.md)가 출력한 새 디렉터리를 각각 `mac`, `ios`에 지정한다. Homebrew 검사는 별도 임시 접두사와 로컬 Cask를 사용한다. Xcode 시뮬레이터 결과는 두 xcresult로 분리한다.
2. [Windows 빌드](../../../rust/platform/windows/packaging/README.md)의 LLVM-MinGW와 Microsoft MSIX SDK로 x64·ARM64의 새 폴더를 만든다. 둘을 담은 상위 폴더가 `windows`다. Windows에서 수행할 설치 검증은 [격리된 Windows CI](../../../rust/platform/windows/packaging/ci-windows.ps1)를 사용한다.
3. [릴레이 교차 검증](../../../rust/apps/relay/README.md)에 사용하는 기존 .NET 10 CodeRim.Core 빌드 경로를 `WINDOWS_CORE`에 지정한다. [사이트](../../../rust/apps/site/README.md)는 로컬 Chrome 계열 브라우저가 필요하다. 기존 Mac 서비스 대조에는 [고정된 Swift 의존성의 Debug 빌드](../../../rust/crates/providers/README.md)가 필요하다. 아래 명령에서 `LLVM_MINGW_ROOT`와 `MAKEMSIX`는 각각 LLVM-MinGW 폴더와 Microsoft SDK 실행 파일 경로다. `pwsh`는 PowerShell 7.2 이상을 가리킨다.

```sh
set -e
export LLVM_MINGW_ROOT="${LLVM_MINGW_ROOT:?}"
windows="$PWD/$review/windows"
rust/platform/windows/packaging/cross-build.sh "$windows"
pwsh -NoProfile -File rust/platform/windows/packaging/test-policies.ps1
for arch in x64 arm64
do
  pwsh -NoProfile -File rust/platform/windows/packaging/cross-msix.ps1 \
    -Architecture "$arch" -Layout "$windows/$arch" -MakeMsix "${MAKEMSIX:?}"
done
relay="$PWD/$review/relay"
site="$PWD/$review/site"
(
  cd rust || exit 1
  node crates/providers/tests/script-reference.mjs
  crates/providers/tests/mac-reference.sh
  python3 -B apps/relay/verify.py --windows-core "$WINDOWS_CORE" --output "$relay"
  cargo build --locked -p coderim-site --release --lib --target wasm32-unknown-unknown
  cargo run --locked -p coderim-site -- --bundle "$site" "$PWD/target/wasm32-unknown-unknown/release/coderim_site.wasm"
)
python3 -B website/scripts/test-language.py --site "$site" --require-wasm
python3 -B rust/compat/packages.py --source "$review/source.json" \
  --mac "${mac:?}" --windows "${windows:?}" --ios "${ios:?}" \
  --relay "$relay" --site "$site" --output "$review/packages"
(cd "$review/packages" && shasum -a 256 -c SHA256SUMS)
bundle="$PWD/$review/packages"
(cd rust && cargo run --locked -p xtask -- bundle "$bundle" && cargo run --locked -p xtask -- implementation)
git diff --check
```

[검사 도구](../../../rust/xtask/README.md)의 대장 판정은 현재 문서와 증거 연결을 확인한다. 환경 통과를 추정하지 않는다. 임시 Homebrew 경로에 설치·제거 시험을 수행한다. 공개용 서명·공증과 운영 배포는 포함하지 않는다.

<a id="remaining"></a>
## 남은 검증과 중단 기준

아래는 이 호스트의 검사로 대체할 수 없는 12개 항목이다. [검증 대장](../coverage.md)에서는 모든 대상 환경을 통과한 기능이 2개(C04·D05)이며 서비스와 제안은 각각 0개다. 서비스 70개 중 Mac 네이티브 합성 검사는 70개, Windows 네이티브 검사는 0개, 양쪽 실계정 검사는 각각 0개다. 대조할 후보와 입력 기록을 유지한다. 서명이나 설치 과정에서 바이트가 달라지면 변경된 파일의 새 해시와 관련 검사를 다시 기록한다.

| 항목 | 다음 환경 | 확인할 내용 |
|---|---|---|
| M0.5·M2.6 | Windows x64·ARM64, Mac 설치 환경 | 기존·신규 앱의 시작·유휴와 1만·10만 건 최초 수집·재검사·한 줄 추가. Mac 패널 실험과 전체 앱 시작을 구분한다. |
| M1.4·M3.6·M4.7 | Windows와 Mac 그래픽 세션 | Windows 네이티브 CLI·트레이·한도·화면 배율과 다중 모니터, Mac 추가 화면, 키보드·보조 기술, 절전 및 실제 알림 전달을 확인한다. |
| M5.6·M6.5 | 격리된 시험 계정, OS 보관소와 로컬 도구 | 두 OS의 각 로그인 경로와 취소·전환·실패를 확인한다. 70개 서비스의 양쪽 네이티브와 실제 연결 결과를 [대장](../coverage.md#providers)에 구분해 기록한다. |
| M7.5 | 설치한 Mac 위젯, 실제 iPhone과 시험용 APNs | 위젯 선택 이전과 갱신, 카메라, 잠금 화면, Dynamic Island, 전경·백그라운드 전송과 중단을 확인한다. |
| M8.2·M8.3·M8.4 | Intel Mac, 승인된 서명·공증, Windows Installer와 격리된 2.1.41 설치 | 설치·자동 실행·업데이트 인계·실행·복구·제거를 양쪽 아키텍처에서 검사한다. 기존 설치를 정지한 뒤 재검사·활성화·새 기록·복구와 중단 지점을 확인한다. |
| M9.5 | 최종 서명 후보와 같은 환경 | 변경된 제품의 영향 범위를 다시 검사하고 설치 파일·해시·성능·복구 증거를 동일 버전에 연결한다. |

## 운영 전환과 복구

1. **현재 상태**  별도 앱 ID와 시험판 저장소, 합성 로그·프로필·테스트 릴레이를 사용했다. 사용자의 기존 설치와 설정을 교체하거나 실제 계정에 접속하지 않았다. 운영 사이트·릴레이·업데이트 피드와 원본 로그를 변경하지 않았다. 로컬 패키지와 소스 변경은 이 작업 트리에 있다.
2. **이전**  [한국어 안내](../../../docs/ko/rust-preview.md)와 [명령](../../../rust/README.md#test-migration)에 따라 빈 시험판 위치에서 미리보기의 원본별 합계와 제외 항목을 확인한다. 기존 앱과 쓰기 작업을 중단하고 승인한 입력이 그대로일 때만 복사본을 활성화한다. 변경된 원본은 다시 미리 본다.
3. **중단**  설명되지 않은 수량 차이, 삭제 기록 재등장, 계정 혼동이나 잘못된 알림, 동의 없는 요청, 호환·복구·서명 확인 실패가 하나라도 발생하면 전환을 멈춘다. 시험판은 메뉴·트레이에서 종료하고 각 저장소를 분리해 보존한다. 마지막 정상 배포를 유지한다.
4. **복구**  활성화 후 변경이 없다면 `--rollback`으로 복사본을 비활성화한다. 신규 사용량이나 삭제가 있으면 자동 역변환을 차단한다. 최신 시험판 폴더 전체를 보존하고 `--recover`로 읽기 전용 조회를 한다. 원본에 새 기록·삭제가 자동 전달되지 않는다. 삭제 요청이 보류된 경우 원래 DB와 요청을 함께 두고 삭제를 먼저 마친다. 중단된 되돌리기는 [복구 명령](../../../rust/README.md#interrupted-rollback)으로 확인한다. 복구용 사본과 새 DB를 서로 덮어쓰지 않는다.
5. **배포 조건**  B를 모두 확인하고 별도 요청이 있을 때 [출시 절차](../execution.md#release)에 따른다. 내부 시험 → 별도 설치 → 선택 업데이트 → 일반 업데이트 순서다. 각 구간에서 이전·복구와 기존 클라이언트·릴레이 조합을 확인한다. 릴레이나 사이트 문제가 나타나면 확대를 중단하고 마지막 호환 버전을 유지한다. 복구 사본은 검증이 끝나기 전에 일괄 삭제하지 않는다.
