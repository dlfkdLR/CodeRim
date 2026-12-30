# Windows 후보 제작과 복구 검증

기본 빌드 `preview`는 기존 제품과 설치 위치, ProductCode, UpgradeCode, 구성 요소 GUID, 레지스트리, 시작 메뉴와 명령 별칭을 분리한다. `migration-lab`은 기존 MSI의 업그레이드 경로를 시험하므로 일회용 Windows VM에서만 사용한다. 여기서 만든 ZIP·MSI·MSIX는 게시자 서명이 없는 내부 시험용이다. 운영 업데이트 피드와 기존 설치 프로그램에 게시하지 않는다.

## Windows CI에서 한 번에 실행

[Windows 워크플로](../../../../.github/workflows/windows.yml)는 변경 범위를 확인한 뒤 .NET 빌드와 [Rust 검증](ci-windows.ps1)을 별도 실행기에서 동시에 시작한다. `test-and-package`는 기존 x64 검사와 `rust-x64`를, `native-arm64`는 기존 ARM64 검사와 `rust-arm64`를 모두 요구한다. [x64 이미지](https://github.com/actions/runner-images/blob/main/images/windows/Windows2025-Readme.md)는 Windows Server이고 [ARM64 이미지](https://github.com/actions/partner-runner-images/blob/main/images/arm-windows-11-image.md)는 Windows 11이다. Windows 11 x64 사용자 데스크톱에서의 화면·입력·접근성 검사는 별도로 기록한다.

아래 명령은 `CI=true`와 전용 `RUNNER_TEMP`가 지정된 일회용 Windows 호스트에서만 실행한다. ARM64 호스트에서는 `-Architecture arm64`를 사용한다. 실제 MSI 설치 및 제거가 포함되며 두 호스트 모두 Explorer가 필요하다.

PR과 `main` 푸시에서는 Windows에 영향을 주는 변경이 있을 때 두 아키텍처에서 `-Phase pr-app`과 `-Phase pr-data`를 병렬로 실행한다. 패키지 정책, 형식, Clippy, 워크스페이스 테스트, 디버그 빌드, CLI 호환성을 검사한다. .NET 빌드와 코어 테스트는 관련 파일이 바뀌면 실행한다. 트레이와 설치 동작은 전체 검사에서 확인한다.

`v*` 태그를 푸시하거나 Windows 워크플로를 수동으로 전체 실행하면 각 아키텍처의 워크스페이스 검사(`-Phase workspace`)와 수집기·패키지·설치 검사(`-Phase candidate`)를 별도 실행기에서 병렬 처리한다. 양쪽 결과가 모두 필요하며 한쪽이 실패해도 다른 쪽 검사는 계속한다. 아래처럼 단계를 지정하지 않으면 전체 검사를 순서대로 수행한다. 워크스페이스의 `checks.json`과 SHA-256은 이름 끝에 `-workspace`가 붙은 묶음에 별도로 보관한다.

[작업 표시줄 준비 단계](ci-taskbar.ps1)는 Windows 기본 아이콘으로 등록과 버전 설정을 확인한다. 기본 아이콘 등록에 실패한 일회용 GitHub 호스팅 실행기에서만 같은 세션의 첫 로그인 창을 닫거나 Explorer를 재시작한다. 트레이 아이콘 등록과 재실행은 실제 패키지로 검증하며, 기본 아이콘 등록만으로는 통과할 수 없다.

```powershell
./rust/platform/windows/packaging/ci-windows.ps1 -Architecture x64 -DisposableHost
```

1. 네이티브 PowerShell, 저장소에 고정한 Rust MSVC 호스트, Python과 .NET을 확인한다. [공통 검사](../../../../Scripts/verify_rust.py)로 워크스페이스와 실제 Win32 컨트롤을 검사한다. [수집기 비교](test-collector.ps1)는 같은 1만·10만 건에 구·신 수집기를 다섯 차례씩 실행한다.
2. 같은 코드에서 ZIP·MSI·MSIX를 만들고, 서명 전 MSIX의 파일을 대조한다. ZIP에서 꺼낸 GUI에 연결·취소·재시도와 70개 서비스 전체 테스트를 반복한다. 네이티브 설정 화면과 CLI의 합계가 맞아야 한다.
3. 첫 설치, 선택 사항인 CLI 경로 등록, 업그레이드 중 고의 실패 후 롤백, 정상 업그레이드, 다운그레이드 거부, 손상된 파일 복구, 재실행과 제거를 확인한다. 이전 설치는 격리 복사본에서 다시 컴파일한 시험용 2.1.40이다. 관리형 ZIP 표식, 일반 ZIP에서 전환, 자동 시작 소유권과 합성 사용자 파일 보존도 검사한다.
4. [결과 대조](ci-reports.ps1)에서 각 보고서와 실제 ZIP·MSI·MSIX의 해시, 아키텍처, 수치와 표본 수를 대조한다. 하나라도 실패하거나 누락되면 작업이 실패한다. 실행 가능한 다른 검사는 별도로 마친다.

7일간 보관하는 `CodeRim-Rust-Checks-x64`와 `CodeRim-Rust-Checks-arm64`에는 `checks`, `build`, `collector`, `process`, `native`, `installer`, `unsigned-msix` JSON 및 SHA-256만 포함한다. 원시 MSI 로그, 사용자 경로, 스냅숏·DB, 서비스별 입력, 실행 파일은 이 결과 묶음에 넣지 않는다. 실행이 중단된 경우 생성된 요약만 남을 수 있다.

| 별도 검사 | 입력과 범위 |
|---|---|
| 실제 2.1.41에서 전환 | 초기화한 VM과 `-MigrationLab`, `-PreviousMsi`, `-PreviousSha256`을 사용한다. 일반 CI의 합성 업그레이드와 구분한다. |
| 시험 서명 MSIX | 기존 신뢰 정책에서 유효한 별도 서명본을 `-TrustedMsix`로 전달한다. 자체 서명, 신뢰 저장소 편집, 설치 제한 변경을 수행하지 않는다. |
| 기존 배포판의 서명된 MSI | 기존 수동 입력 `msi_handoff=true`는 기존 .NET 릴리스 후보용이다. Rust 단계는 이 작업의 초안 릴리스, 권한, 서명 키와 토큰을 사용하지 않는다. |
| Rust 게시자 서명·실제 전달 | 정확히 같은 미리보기 MSI의 매니페스트에 대한 승인된 서명이 있어야 한다. 아래 `-InteractivePreviewSignature` 시험으로 확인한다. 서명 전 파일 일치 결과의 `publisherVerified`는 `false`로 유지한다. |

## 빌드

저장소 루트에서 시작한다. OS별 공통 버전은 [Cargo.toml](../../../Cargo.toml)에 있다. Windows Installer의 숫자 버전은 2.1.41이고 빌드 식별자는 `2.1.41-rust.1`이다. 정식 배포판과 미리보기는 서로 업데이트하지 않는다. 미리보기는 사용자가 확인을 시작하고 서명된 후속 빌드의 설치와 재시작을 직접 승인할 때만 업데이트한다.

### macOS에서 두 Windows 타깃 교차 빌드

공식 [LLVM-MinGW](https://github.com/mstorsjo/llvm-mingw/releases) UCRT 도구를 작업용 디렉터리에 풀고 해당 릴리스의 체크섬을 대조한다. 예를 들어 이 작업에 사용한 20261215 macOS universal tar.xz의 SHA-256은 `b4351e7d29b9b0a706802a29e9006b0c617e06608d8d781d521d463c783bf46c`이다. Python 3는 Cargo 출력 경로만 읽는다.

```sh
(cd rust && rustup target add x86_64-pc-windows-gnullvm aarch64-pc-windows-gnullvm)
export LLVM_MINGW_ROOT=/path/to/llvm-mingw
rust/platform/windows/packaging/cross-build.sh .build/rust-rewrite/windows/check-01
```

새 경로 아래의 `x64`·`arm64`에 ZIP, 체크섬, 세 가지 파일 목록과 WiX·Store 입력이 생긴다. 빌드는 MSVC 대상 검사와 별개다.

### 공개 MSIX SDK로 서명 전 패키지 검증

macOS arm64에서 [Microsoft의 MSIX SDK](https://github.com/microsoft/msix-packaging/tree/25a65f5c1690930813bcc10cdf1d59fa865f2bb1)를 임시 경로에 빌드했다. [공식 빌드 옵션](https://github.com/microsoft/msix-packaging/blob/25a65f5c1690930813bcc10cdf1d59fa865f2bb1/makemac.sh)의 패키징, Xerces 스키마 검증, SDK zlib을 사용한다. 다음은 CMake 3.31.10, Xcode, PowerShell 7.2 이상에서 재현하는 예다. 설치나 시스템 설정 변경은 필요 없다.

```sh
set -eu
sdk=$(mktemp -d)
ref=25a65f5c1690930813bcc10cdf1d59fa865f2bb1
curl -fsSL "https://codeload.github.com/microsoft/msix-packaging/tar.gz/$ref" -o "$sdk/src.tar.gz"
(cd "$sdk" && printf '%s  src.tar.gz\n' a9c28df8f9bad329b811c0fae6ddf7870aa866327c3836a39c3966064d0a549b | shasum -a 256 -c -)
mkdir "$sdk/src"
tar -xzf "$sdk/src.tar.gz" -C "$sdk/src" --strip-components 1
cmake -S "$sdk/src" -B "$sdk/build" -DCMAKE_BUILD_TYPE=MinSizeRel \
  -DXML_PARSER=xerces -DUSE_VALIDATION_PARSER=on -DUSE_MSIX_SDK_ZLIB=on \
  -DMSIX_PACK=on -DMSIX_SAMPLES=off -DMSIX_TESTS=off -DMACOS=on \
  -DCMAKE_TOOLCHAIN_FILE="$sdk/src/cmake/macos.cmake" -DCMAKE_OSX_ARCHITECTURES=arm64 \
  -DCMAKE_DISABLE_FIND_PACKAGE_Git=ON
cmake --build "$sdk/build" --target makemsix --parallel 4
for arch in x64 arm64; do
  pwsh -NoProfile -File rust/platform/windows/packaging/cross-msix.ps1 \
    -Architecture "$arch" -Layout ".build/rust-rewrite/windows/check-01/$arch" \
    -MakeMsix "$sdk/build/bin/makemsix"
done
```

[`cross-msix.ps1`](cross-msix.ps1)은 새 `msix-sdk/` 디렉터리에 정식 MSIX 컨테이너, SHA-256 파일과 `sdk.json`을 남긴다. 생성한 파일의 목록·크기·해시를 대조하고 SDK로 다시 푼 뒤 모든 파일과 64 KiB 블록의 SHA-256을 독립적으로 확인한다. `-ss`는 직접 생성한 서명 전 패키지의 압축 해제에만 사용한다. Windows의 기본 MakeAppx 경로와 서명·설치 검사는 그대로 유지한다.

2026-12-28의 `.build/rust-rewrite/windows/candidate-05`는 두 아키텍처 모두 파일 88개가 일치했다. x64 블록 381개와 ARM64 블록 359개가 통과했다. 각 결과의 `sdk.json`은 해당 빌드 해시에만 적용된다.

### MSI 도구의 실행 조건

동일한 두 레이아웃에 [WiX 5.0.2](https://github.com/wixtoolset/wix/releases/tag/v5.0.2)를 macOS에서 실행했다. `wix build Package.wxs Payload.wxs`는 Windows 경로 문법 검사 중 `WIX0389`와 `WIX0027`로 실패했다. 경로가 없는 별도 최소 예제도 Windows Installer의 `msi.dll` 로드 지점에서 `WIX0001`로 실패했다. 두 대상 모두 MSI가 생성되지 않았다. 아래의 Windows 작업으로 실제 설치 파일을 생성하고 검증한다.

### Windows 11 네이티브 빌드

각 아키텍처의 네이티브 PowerShell 7.2 이상, Rust MSVC, Visual Studio C++ 도구, Windows 11 SDK, WiX 5.0.2와 Python 3가 필요하다. 아래에서 x64와 arm64를 각 호스트에 맞춰 실행한다. SDK의 RC, WiX와 MakeAppx는 빌드 시에만 필요하다.

```powershell
$wix = Join-Path $env:RUNNER_TEMP 'wix-5.0.2'
dotnet tool install wix --version 5.0.2 --allow-roll-forward --tool-path $wix
if ($LASTEXITCODE -ne 0) { throw 'WiX setup failed' }
$env:PATH = "$wix;$env:PATH"
$tools = 'rust/platform/windows/packaging'
$arch = 'x64'
$out = ".build/rust-rewrite/windows/native-01/$arch"
& "$tools/package.ps1" -Architecture $arch -Output $out
& "$tools/test-native.ps1" -Architecture $arch -Layout $out
& "$tools/test-msix.ps1" -Architecture $arch -Layout $out
& "$tools/test-collector.ps1" -Architecture $arch -Output "$env:RUNNER_TEMP/collector-$arch"
```

패키징 과정에서 Windows Installer를 읽기 전용으로 열어 [대상 플랫폼](https://learn.microsoft.com/en-us/windows/win32/msi/template-summary), 제품 번호·버전·업그레이드 번호, 파일별 구성 요소·이름·크기, 내장 캐비닛 여부를 검사한다. 이 단계는 설치를 실행하지 않는다. 설치 후 파일의 실제 바이트 대조는 일회용 VM에서 수행한다.

교차 빌드 결과를 사용할 경우 `-Output`을 `-Layout`으로 바꾸면 동일 바이트를 검증한 뒤 MSI·MSIX를 만든다. `-Layout ... -ValidateOnly`는 macOS에서도 ZIP·파일 목록·XML만 검사한다. 사용 중인 소스 커밋과 리소스의 바이트가 일치해야 한다. `test-native.ps1`은 실제 ZIP을 풀어 앱을 두 번 시작하고 업데이트 도우미 6개 거부 경로, CLI, 합성 마이그레이션과 재시작을 검사한다. 네이티브 실행, 다중 모니터, 키보드, Narrator, DPI 및 포커스 검증은 [셸 검사](../README.md)를 따른다. [비교 수집기](../../../compat/baseline/windows/README.md)는 .NET 10 SDK도 필요하며 앱 설치 없이 실행한다.

`native-*/process.json`은 ZIP·도우미·CLI 검사까지만 기록한다. 이어서 Explorer가 있는 세션에서 트레이, 제공업체 연결 흐름과 마이그레이션 검사가 모두 성공해야 `native-*/native.json`이 생긴다. 트레이가 없는 비대화형 CI에서 프로세스 검사만 성공한 경우 네이티브 UI 검사는 실패로 남는다.

## 일회용 VM에서만 실행할 시험

기존 설치, 관련 제품 등록, 바로가기, 시작 항목이나 CLI 경로가 없는 격리된 Windows CI VM에서 수행한다. 테스트가 설치·제거를 수행하므로 개인 장비에서 실행하지 않는다. 서명이나 인증서 신뢰 설정을 변경하지 않는다. 성공 시 JSON 요약과 빌드 해시를 보관한다. 원시 MSI 로그에는 로컬 경로가 있으므로 외부에 올리지 않는다. 실패·시간 초과 시 VM을 격리하고 원인을 확인한다. 설치 서비스 강제 종료나 자동 재시작은 하지 않는다.

```powershell
& "$tools/test-installer.ps1" -Architecture $arch -Layout $out -DisposableHost
```

첫 설치, 실행, 제거 후 시험용 이전 MSI를 설치한다. 별도 실패 패키지가 InstallExecute 다음에 실패하도록 구성해 파일, 바로가기, 제품 등록과 PATH가 복구됐는지 대조한다. 이어서 업그레이드, 다운그레이드 거부, 검증된 시험용 CLI 파일 1개 제거 후 복구, 재실행과 제거를 검사한다. 기본 경로의 [합성 이전판](previous.py)은 현재 소스를 임시 폴더에서 오프라인으로 다시 빌드한다. 숫자 버전이 2.1.40인 GUI·도우미와 별도의 CLI·브리지, 변경된 설치 표식·파일 목록을 사용한다. 이 시험은 배포했던 이전 버전과의 호환을 증명하지 않는다.

[설치 시험](test-installer.ps1)은 후보·주입한 실패본·이전판 각각에서 Windows Installer의 아키텍처, 제품명, 두 제품 식별자, 버전을 확인한 뒤 설치한다. GNU LLVM으로 교차 빌드한 후보를 가져온 경우에도 같은 CPU용 MSVC와 로컬 Cargo 캐시로 합성 이전판을 만든다. 파일 목록, 시작 메뉴, PATH, 직접 만든 시작 항목과 다른 프로그램의 시작 항목, 첫 실행 때 생성한 시험용 프로필의 해시를 대조한다. 일반 ZIP 전환은 합성 이전판을 ZIP으로 풀어 시험한다. 고의 실패로 롤백한 뒤 다시 설치하고 복구·제거까지 거쳐 별도 텍스트 파일 보존과 CLI 경로 개수를 확인한다. 관리형 ZIP 표식이 있으면 설치를 거부해야 한다.

미리보기 MSI는 기본 설치에서 PATH를 바꾸지 않는다. `ADDLOCAL=Application,CommandLine`을 명시하면 사용자 PATH 끝에 미리보기 전용 `bin`이 추가된다. 시험에서는 이 옵션을 별도로 설치해 `coderim-preview version`을 확인하고 제거 후 기존 PATH와 비교한다. ZIP은 `bin\coderim-preview.cmd` 또는 `CodeRimCLI.exe`로 직접 실행한다.

이전 MSI에서 선택한 PATH 등록은 업그레이드와 복구 후에도 유지한다. 같은 숫자 버전 안에서는 `-rust.N`을 별도로 비교해 더 낮거나 같은 리비전의 다른 제품 설치를 거부한다. 등록된 제품 자체의 복구와 제거는 계속 사용할 수 있다. 미리보기 폴더나 시작 메뉴 바로가기가 이미 있으면 기존 MSI 또는 `CodeRim.exe`·`CodeRim.bootstrap.json`·`bin\coderim-preview.cmd`가 함께 있는 미리보기 ZIP만 전환 대상으로 삼는다. 관리형 ZIP의 `.coderim-install.json`이 있으면 이 전환도 거부한다. 기존 파일이 거부 사유라면 보존할 내용을 확인하고 별도 위치에 보관한다.

첫 설치와 복구 직후 각각 새 시험 디렉터리에서 [연결·취소·재시도 및 CLI 대조](../README.md)를 실행한다. `installer.json`의 `freshFlowTotals`와 `repairedFlowTotals`에 결과를 남긴다. 신뢰할 수 있는 시험용 MSIX를 제공하면 같은 절차를 설치된 앱 및 `coderim-preview.exe` 별칭으로 확인한다.

실제 2.1.41 업그레이드 검증은 별도 초기화된 VM에서 해당 아키텍처의 보관된 MSI와 독립적으로 확인한 SHA-256을 입력한다. 이전 버전과 후보의 MSI 숫자 버전이 같으므로 이 경로는 다운그레이드 거부 시험을 생략한다.

```powershell
$lab = ".build/rust-rewrite/windows/migration-01/$arch"
& "$tools/package.ps1" -Architecture $arch -Output $lab -MigrationLab
& "$tools/test-installer.ps1" -Architecture $arch -Layout $lab -PreviousMsi $reference -PreviousSha256 $expectedDigest -DisposableHost
```

MSIX는 기본적으로 서명 전 컨테이너와 모든 파일을 대조한다. 기존 신뢰 정책에 맞는 테스트 서명본이 있는 경우에만 `test-msix.ps1`에 `-TrustedMsix $signed -DisposableHost`를 추가해 설치, 두 별칭 실행과 제거를 검사한다. SDK 패키징, 로컬 서명 및 Microsoft Store 인증은 서로 독립된 결과다.

## 서명된 미리보기 업데이트

미리보기 MSI로 설치한 앱의 **업데이트 확인**에서 **GitHub에서 릴리스 확인** 또는 **컴퓨터에서 MSI 선택**을 선택한다. 로컬 설치 파일에는 같은 이름 뒤에 `.manifest.json`, `.manifest.sig`가 붙은 파일 두 개가 필요하다. 네트워크 경로는 공식 저장소의 `vX.Y.Z-rust.N` 사전 릴리스에서만 같은 아키텍처의 세 파일을 확인한다. 게시자 서명과 더 높은 버전을 확인한 뒤 **검증 후 설치하고 재시작**을 선택해야 준비를 시작한다. 서명 누락, 버전·CPU 불일치, 파일 검증 실패, 사용자의 취소가 발생하면 설치를 시작하지 않는다.

[패키징](package.ps1)은 Windows에서 WiX 컴파일과 MSI 파일 행 대조를 마친 뒤 서명 전 매니페스트를 만든다. 스키마 2는 `CodeRim.Windows.RustPreview`, 숫자 버전과 빌드 번호, 아키텍처, 파일명, 크기, MSI SHA-256, ProductCode, 설치 파일 전체 목록의 SHA-256을 함께 담는다. 기존 릴리스 공개키로 문서 원문의 Ed25519 서명을 확인한다. 서명 생성, 신뢰 정책 변경, 게시 기능은 패키징에 포함하지 않는다. 매니페스트 서명과 Authenticode 상태는 별개다.

[앱](../../../apps/update-worker/src/windows/handoff.rs)은 등록한 미리보기와 앱의 실행 위치를 확인하고 작업별 폴더에 새 파일을 준비한다. [도우미](../../../apps/update-worker/src/windows/worker.rs)는 MSI 파일과 데이터베이스, 설치된 전체 파일, 원래 프로세스의 경로·PID·생성 시각을 다시 확인한다. 요청과 동의 파일은 작업별로 구분한다. 사용자가 승인한 GUI가 정상 종료한 후에만 Windows Installer를 한 번 실행한다. 프로세스 환경은 파일이나 명령줄에 기록하지 않는다.

[결과 판정](../../../apps/update-worker/src/transaction.rs)은 설치가 끝난 뒤 등록된 제품과 모든 파일을 다시 대조한다. 설치 성공 또는 원상 복구를 확인하면 재시작한다. 새 GUI가 트레이와 엔진 연결을 초기화하고 자신의 PID를 알려야 재시작 성공으로 기록한다. 설치 결과만 확인된 상태, 재시작 실패, 재부팅 필요, 복구 필요를 구분한다.

- 작업 기록은 `%LOCALAPPDATA%\Programs\.CodeRimRustPreviewUpdate\Launchers\<id>`에 보관한다. `install-result.json`은 재시작 전 상태이며 `completion.json`과 `Results\msi-<id>.json`이 최종 결과다. `Status`는 전체 결과, `InstallStatus`는 설치 판정, `Restart`는 재시작 여부, `Stage`는 판정 단계다.
- 미리보기의 `--msi-update`는 설치 후 재실행 확인 또는 Windows 재부팅 필요 상태에서만 종료 코드 0을 반환한다. 취소, 다른 설치 진행, 원상 복구, 종료 시간 초과는 각각 결과에 기록하고 실패 코드를 반환한다. 최종 기록 쓰기가 하나라도 실패하면 `Stage=Receipt`로 보고하고 확인된 설치·재시작 결과는 유지한다.
- 결과가 없거나 설치 중단 여부가 불분명하면 중복 실행을 피하고 작업 기록을 보존한다. 서비스에서 작업을 마친 뒤에만 등록된 미리보기 제품의 복구 기능과 검증한 원본 MSI를 사용한다. 계정과 사용량 기록은 별도로 보관한다. 정식 설치에 미리보기 복구 명령을 적용하지 않는다.
- 일반 CI는 서명 없는 후보의 거부와 수동 실행만 기록한다. `automaticRestartVerified=false`를 유지한다. 승인된 매니페스트 서명이 별도로 있으면 새 일회용 VM에서 다음 검사를 실행한다.

```powershell
& "$tools/test-installer.ps1" -Architecture $arch -Layout $out -DisposableHost -InteractivePreviewSignature $signature
```

이 검사에서는 설치한 이전판의 **업데이트 확인**에서 로컬 MSI를 선택한다. 안내한 시험 파일과 버전을 확인한 뒤 재시작을 승인한다. 도우미의 두 결과 파일과 다시 실행된 단일 GUI의 PID·버전을 검사한 뒤 안내에 따라 트레이에서 종료한다. 이 경로만 `signedManifestVerified=true`와 `automaticRestartVerified=true`를 기록한다. 운영 설치나 업데이트 피드는 사용하지 않는다.

## 설치 없이 실행하는 회귀 검사

```sh
(cd rust && cargo test --locked --all-features -p coderim-update-worker -p coderim-windows)
pwsh -NoProfile -NonInteractive -File rust/platform/windows/packaging/test-policies.ps1
```

합성 서명과 실행할 수 없는 PE 모양의 시험 데이터로 승인·서명 실패·중단된 복사·파일 누락·실패한 설치·정상 및 불완전한 복구·재시작 실패를 재현한다. 실제 MSI 실행과 PC 재시작은 이 검사에 포함하지 않는다.

## 구성과 업데이트

- [Rust 패키저](../../../apps/update-worker/src/package.rs)가 네이티브 앱·CLI·Claude 브리지·업데이트 도우미, 기존 저장소의 가격표, 제공업체 로고, 아이콘, 라이선스와 Cargo 의존성 고지를 묶는다. 기존 C# 실행 파일이나 .NET 런타임은 포함하지 않는다. Store 패키지는 자체 업데이트 도우미와 CMD 별칭을 제외한다.
- [의존성 고지 생성기](../../../apps/update-worker/src/package/notices.rs)는 대상별 의존성의 라이선스 본문을 확인한다. 본문이 없는 패키지가 있으면 빌드를 중단한다. `winapi` GNU 가져오기 라이브러리 두 개는 동일한 저장소·레지스트리·라이선스를 가진 잠금 파일 속 `winapi`의 MIT 및 Apache-2.0 본문을 사용한다.
- [리소스 어댑터](resources.rs)는 앱과 도우미에 버전·아이콘·PerMonitorV2 매니페스트를 삽입한다. MSI 설치에만 WiX가 만든 설치 관리자 데이터가 필요하다. 호환 경로는 기존 Installer/Package.wxs의 구성 요소 ID와 설치 경로를 유지한다.
- [도우미](../../../apps/update-worker/src/main.rs)의 `--inspect-payload`는 모든 실행 파일의 PE 아키텍처와 GUI·도우미 버전까지 읽기 전용으로 대조한다. `--verify-preview-msi`는 미리보기 전용 원문 서명과 설치 파일을 확인하며 Windows에서는 MSI 데이터베이스까지 대조한다. `--verify-msi`는 내장 공개키로 원문 서명·플랫폼·증가 버전·이름·크기·SHA-256을 확인한다. 서명 없이 ZIP 설치 또는 복구를 지시하면 기존 미설정 상태 7을 반환한다. 이전 서명형 ZIP 설치는 기존 정식 채널을 유지한다.
- `--msi-update`는 설치 등록, 경로, 부모 프로세스, 파일, 명시적 동의와 프로세스 종료를 확인한 뒤 Windows Installer를 실행한다. 종료 코드만으로 성공·롤백을 판정하지 않는다. 결과가 불명확하면 재실행하지 않고 복구 자료를 유지한다. 프로필 DB의 복원과 설치 관리자의 바이너리 롤백은 별도로 검증한다.
