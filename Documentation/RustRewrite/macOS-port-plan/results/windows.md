# R8 Windows 두 아키텍처 검사

[통합 판정](../verification.md#r8) · [Windows 빌드 안내](../../../../rust/platform/windows/packaging/README.md) · [실행 파일과 ZIP 해시](windows.json) · [재검사 코드](probes/windows_payload.py)

2026년 12월 28일 UTC에 macOS 27.3.1 arm64에서 Rust 1.100.1과 기존 LLVM-MinGW UCRT 20261215 환경을 사용했다. 보관된 LLVM-MinGW 압축 파일은 빌드 안내의 SHA-256 `b4351e7d29b9b0a706802a29e9006b0c617e06608d8d781d521d463c783bf46c`와 일치했다. 네 Rust 대상과 의존성 캐시는 이미 설치되어 있었다. 저장소의 일반 빌드와 분리한 임시 경로에 결과를 만들었다.

## 빌드와 레이아웃

`6ae4bb7132a7d5af9088530f8f62c4edcefa0f2b`에 작업 중인 수정 사항을 포함한 `2.1.41-rust.1`을 빌드했다. 빌드 전, 패키징 직후, CLI·레이아웃 검사 뒤 세 차례에 걸쳐 입력 809개가 일치했다. 입력 목록의 해시는 `0b394fc3ae73d29bd5d803b3c973f152c9b8b27baef115c5b71aeec0bb4a6184`다. 초기 검증 중 병행 작업으로 macOS 노치 소스가 달라진 회차는 `source snapshot mismatch`로 제외했다. 아래 수치와 [결과 파일](windows.json)은 최종 재검사 결과다. 두 번 대조한 패키지 검사 JSON도 바이트 단위로 일치했다.

| 항목 | x64 | ARM64 |
|---|---:|---:|
| GNU LLVM 릴리스 빌드 | 통과 | 통과 |
| GUI·CLI·Claude 브리지·업데이트 도우미 PE | 4개 | 4개 |
| ZIP 크기 | 9,146,594 B | 8,625,020 B |
| ZIP 항목 | 77개 | 77개 |
| MSI 준비 파일 | 78개 | 78개 |
| Store 준비 파일 | 88개 | 88개 |
| 서비스 로고와 Store 이미지 | 65개와 13개 | 65개와 13개 |
| 의존성 고지 | 179개 | 178개 |
| GNU LLVM·MSVC 대상 Clippy | 모두 통과 | 모두 통과 |

[기존 패키지 검사](../../../../rust/compat/packages.py)로 ZIP의 경로·내용·체크섬, 대상별 PE 구조, 빌드 기록과 리소스, 업데이트 도우미와 GUI의 대응 관계, Store에 도우미가 없는 조건을 대조했다. 두 WiX XML 입력의 구문도 읽었다. MSVC 대상은 C 의존성에 LLVM-MinGW 도구를 지정해 Clippy까지 검사했다. 링크와 실행은 확인하지 않았다.

## Mac에서 실행한 Windows 회귀 검사

- [Windows 모델](../../../../rust/platform/windows/src/model.rs) 등 19건, 업데이트 도우미 27건, 패키지 생성기 6건과 통합 시험 3건이 통과했다. 배율과 모니터 경계, 드래그, 펼친 뒤의 클릭 영역, 서비스 선택과 목록 스크롤, 접근성 이름, 화면 보호 중 알림 철회를 포함한다.
- Darwin 릴리스 CLI와 Claude 브리지를 같은 폴더에 둔 뒤 Windows 프로필로 [기준 검사](../../../../rust/compat/baseline/windows/check.py) 8건과 [회귀 검사](../../../../Windows/tests/cli_regression_tests.py) 7묶음이 통과했다. 부분·오래된 결과, 통화, 계정 분리, 다국어 UTF-8 출력, 표시 가능한 한도와 재시작 캐시의 구별, 표시 전용 계정 정보 제거를 확인했다. 각 입력은 합성 자료다. 초기 검사에서 CLI만 빌드한 실행은 브리지 누락으로 실패했다. 같은 릴리스의 브리지를 빌드한 뒤 전체를 다시 실행했다.

## 재실행 명령

저장소 루트의 셸에서 설치된 도구 위치를 `LLVM_MINGW_ROOT`에 지정한다. 각 검사에 새 출력 경로를 사용한다.

```sh
set -eu
base="$(mktemp -d "$PWD/.build/windows-r8.XXXXXX")"
export CARGO_TARGET_DIR="$base/target" CARGO_BUILD_JOBS=2 CARGO_NET_OFFLINE=true
python3 -B rust/compat/packages.py --snapshot "$base/sources.json"
rust/platform/windows/packaging/cross-build.sh "$base/windows" preview
python3 -B Documentation/RustRewrite/macOS-port-plan/results/probes/windows_payload.py \
  "$base/sources.json" "$base/windows" > "$base/audit.json"

(
  cd rust
  . ./platform/windows/packaging/mingw-env.sh
  for target in x86_64-pc-windows-gnullvm aarch64-pc-windows-gnullvm; do
    cargo clippy --offline --locked --workspace --all-targets --all-features --target "$target" -- -D warnings
  done
)
(
  cd rust
  for arch in x86_64 aarch64; do
    export "CC_${arch}_pc_windows_msvc=$LLVM_MINGW_ROOT/bin/${arch}-w64-mingw32-clang"
    export "AR_${arch}_pc_windows_msvc=$LLVM_MINGW_ROOT/bin/llvm-lib"
    cargo clippy --offline --locked --workspace --all-targets --all-features --target "$arch-pc-windows-msvc" -- -D warnings
  done
)
(
  cd rust
  export CARGO_TARGET_DIR="$base/host" CARGO_BUILD_JOBS=2
  cargo build --release --offline --locked -p coderim-cli -p coderim-claude-bridge
  cargo test --offline --locked --all-features -p coderim-update-worker -p coderim-windows --no-fail-fast
  cd ..
  mkdir -p "$base/home/roaming" "$base/home/local" "$base/tmp"
  export HOME="$base/home" USERPROFILE="$base/home" APPDATA="$base/home/roaming"
  export LOCALAPPDATA="$base/home/local" TMPDIR="$base/tmp"
  python3 -B rust/compat/baseline/windows/check.py "$CARGO_TARGET_DIR/release/coderim-preview" --profile windows
  python3 -B Windows/tests/cli_regression_tests.py "$CARGO_TARGET_DIR/release/coderim-preview" --profile windows
)
python3 -B Documentation/RustRewrite/macOS-port-plan/results/probes/windows_payload.py \
  "$base/sources.json" "$base/windows" > "$base/recheck.json"
cmp "$base/audit.json" "$base/recheck.json"
```

## 필요한 별도 환경

- Windows 실행 파일의 직접 실행, 실제 창 캡처와 입력·접근성·트레이·화면 배율은 각각의 Windows 11 x64·ARM64 사용자 데스크톱에서 확인해야 한다. 이번에는 Mac에서 같은 Rust 모델만 실행했다.
- 이 Mac에 PowerShell, WiX 실행 환경과 MSIX SDK 도구가 준비돼 있지 않아 PowerShell 정책 검사와 실제 MSI·MSIX 생성은 수행하지 않았다. 설치·복구·제거·실패 복원은 Explorer, Windows SDK, WiX, MSVC, .NET, Python, PowerShell, `CI=true`와 전용 `RUNNER_TEMP`가 있는 일회용 Windows 시험 환경에서 [ci-windows.ps1](../../../../rust/platform/windows/packaging/ci-windows.ps1)을 각 아키텍처에 맞춰 `-Architecture x64 -DisposableHost` 또는 `-Architecture arm64 -DisposableHost`로 실행해야 한다.
- 승인된 시험 서명이 필요한 설치·자동 재시작, Store 인증과 배포는 미검증이다. 설치 파일 서명, 계정 인증, 업로드와 배포는 하지 않았다.
