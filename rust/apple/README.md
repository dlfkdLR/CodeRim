# CodeRim Preview · Apple 빌드와 검증

Rust 시험판은 기존 앱과 다른 번들 식별자와 데이터 경로를 사용한다. 모든 빌드는 저장소 루트에서 시작하고 새 산출물은 `.build/rust-rewrite/` 아래에 생성한다. 프로젝트 파일은 [생성기](xcode_project.py)가 각 빌드 디렉터리에 만든다. 원본 Xcode 프로젝트, 실사용 계정, 기존 위젯과 로그인 항목은 수정하지 않는다.

| 대상 | 식별자 | 범위 |
| --- | --- | --- |
| macOS 14 이상 | `dev.coderim.CodeRim.RustPreview` | Rust AppKit, 범용 실행 파일, 보조 도구 두 개 |
| macOS 위젯 | `.widget` 접미사 | SwiftUI, WidgetKit, AppIntents |
| iOS 17.2 이상 | `dev.coderim.CodeRim.RustPreview.Mobile` | SwiftUI, 카메라, Keychain, HTTPS, ActivityKit |
| iOS 실시간 현황 | `.live` 접미사 | 잠금 화면, Dynamic Island, LiveActivityIntent |

Apple Silicon Mac, Swift 6과 해당 플랫폼 SDK를 포함한 Xcode, Python 3, Rust 워크스페이스의 도구 모음이 필요하다. 로컬 설치 상태는 `cd rust && rustup target list --installed`로 확인한다.

## macOS

```sh
(cd rust && rustup target add aarch64-apple-darwin x86_64-apple-darwin)
python3 -B rust/apple/macos.py --widgets-only
python3 -B rust/apple/macos.py
python3 -B rust/apple/macos.py --test-homebrew
```

전체 빌드에는 위젯 검증도 포함한다. `mac-preview-*/`에 `CodeRim Preview.app`, Universal ZIP과 DMG, 로컬 `coderim-preview.rb`, `SHA256SUMS`를 만든다. `macos-build.json`은 버전, 기본 커밋, 아키텍처, 컴파일러와 Cargo의 로컬 입력 및 Apple 빌드 소스 해시를 기록한다. Cask에는 해당 DMG의 로컬 파일 주소가 들어간다.

1. Cargo 잠금 파일로 두 아키텍처를 빌드한다. Sparkle 2.9.6은 `CODERIM_SPARKLE_PACKAGE` 또는 기존 SwiftPM 아티팩트를 사용한다. 캐시가 없을 때는 고정된 릴리스 파일을 가져온다. [해시와 고지문](mac_resources.py)을 확인한다.
2. [위젯](Widgets/)은 공통 서비스 목록으로 70개 AppEnum 값을 생성한다. 기존 `CodexMeterUsageWidget`, `CodexMeterLimitsWidget`, `CodexMeterHistoryWidget`, `CodexMeterMetricWidget` 종류와 저장된 파라미터 이름을 유지한다. 9개 크기 조합과 5개 지표, 밝은 화면과 어두운 화면을 합성 데이터로 렌더링한다.
3. 시험판 위젯에 `~/Library/Application Support/CodeRim Preview/Companion/snapshot.json` 한 파일만 읽을 수 있는 예외를 준다. 사용자 지정 시험 데이터 경로는 독립적으로 실행되는 설치형 위젯에 전달하지 않는다. 기존 `coderim-preview://usage`와 `coderim-preview://usage/limits/codex` 같은 [화면별 링크](../crates/presentation/src/widget.rs)를 지원한다. 컴퓨터에서 실제로 연결한 서비스를 다시 확인한다. 연결을 해제했으면 일반 사용량으로 돌아간다. 계정, 세션, 검색어는 링크에 넣지 않는다.
4. 각 구성물을 로컬 임시 서명하고 압축 전후에 번들 ID, 버전, 메타데이터, 리소스, arm64와 x86_64, 중첩 서명을 검사한다. Sparkle이 일회용 키로 서명한 ZIP과 DMG를 확인하고 다른 파일을 거부하는지 검사한다.
5. 임시 위치에서 압축을 풀고 [AppKit 자가 검사](../platform/macos/README.md) 세 가지를 실행한다. 기본 동작과 엔진 조작에 이어 `--self-test-layout`에서 192개 설정 조합, 60개 첫 사용·로그인 조합, 224개 상세 화면 조합과 외곽 크기 기준 창 137개를 확인한다. 같은 패키지의 실제 버튼으로 Codex 연결, 중단, 재시도, Claude 연결과 사용량 표시를 진행한다. 합성 로그를 읽어 토큰 합계 1,200과 200을 확인한다. 화면은 `appkit/`에 저장한다. 같은 실행 파일로 [기록 이전 및 복구 검사](../compat/desktop.py)를 재실행한다.
6. 임시 CLI 링크의 설치와 해제, 충돌 거부, Claude 보조 도구와 기존 설정 표본의 무변경을 검사한다. 두 Terminal 진입점은 공백을 포함한 임시 경로에서 인수 기록용 대역에 연결한다. Terminal, 실제 로그인과 서비스 CLI는 열지 않는다.
7. DMG를 읽기 전용으로 열어 서명, 실행 파일과 Applications 링크를 검사한다. `--test-homebrew`는 Homebrew 구현과 내장 Ruby를 별도 임시 경로에 복사한다. 새 로컬 탭, 가상 홈과 전용 Applications 경로에서 실제 설치, 버전, CLI 링크와 파일 해시, 제거를 확인한다. Homebrew가 부여한 격리 속성을 보존한다. 실행 검사는 같은 바이트를 포함한 로컬 ZIP 추출본에서 한다.

### 업데이트와 로그인 항목

기본 앱은 [공개 배포 설정](../../Config/RustPreview.env)의 저장소와 Sparkle 공개 키를 사용한다. 시험판 업데이트는 `update-feed` 브랜치의 `preview/appcast.xml`과 `rust-preview` 채널을 사용한다. 정식 버전과 분리된 [시험판 피드](https://raw.githubusercontent.com/dlfkdLR/CodeRim/update-feed/preview/appcast.xml)이며, 서명 계정은 로컬 키체인의 `CodeRim-Rust`다. HTTPS, 피드 서명, 압축 해제 전 파일 서명 검사를 요구한다.

**일반 → 업데이트**와 메뉴에서 자동 확인 및 자동 설치를 바꿀 수 있다. Sparkle이 사용자의 선택을 저장한다. `macos.py --update-mode`는 처음 실행할 때의 기본값을 정한다.

| 값 | 동작 |
|---|---|
| `automatic` (기본) | 매일 확인하고 다운로드 후 종료 시 설치한다. 필요하면 승인을 요청한다. |
| `notify` | 매일 확인하고 다운로드 전에 알린다. 기존 `--auto-checks`와 같다. |
| `manual` | 사용자가 확인을 요청할 때만 새 버전을 찾는다. |
| `off` | 피드와 업데이트 설정 없이 빌드한다. |

별도 채널 빌드는 `--preview-feed`와 `--public-key`를 함께 지정한다. HTTPS의 `/preview/` 경로에 있는 XML과 해당 채널의 공개 키를 사용한다.

#### 공식 시험판 피드 준비

1. `rust/Cargo.toml`의 `-rust.N` 버전을 올려 이전보다 큰 빌드 번호를 만든다. 워크스페이스의 잠금 파일과 버전 참조를 맞추고 `python3 -B rust/apple/macos.py`로 새 폴더에 빌드한다.
2. 저장소 루트에서 `python3 -B rust/apple/mac_appcast.py --check-only <빌드_폴더>`로 번들, 피드 설정과 ZIP 일치 여부를 검사한다. 이 단계는 키체인을 사용하지 않는다.
3. 배포 담당자가 서명 계정을 준비한 뒤 같은 명령에서 `--check-only`를 빼면 [피드 도구](mac_appcast.py)가 Sparkle로 ZIP과 XML에 서명하고 검증한다. 결과는 빌드 폴더의 `preview/appcast.xml`이다. 파일을 자동 게시하지 않는다.
4. 출력된 URL에 맞게 `v<버전>` 릴리스에 `CodeRim-Preview-<버전>-macOS-universal.zip`을 올린 뒤 새 피드를 게시한다. 이전 빌드에서 수동 확인, 자동 설치, 재실행을 확인한다.

[로컬 검사](mac_updates.py)는 별도 실행 파일, 일회용 키, 루프백 서버로 Sparkle 수동·자동 확인과 다운로드를 수행하고 변조된 XML과 ZIP의 거부를 확인한다. 다운로드 이후에는 시험 도구가 임시 앱의 교체·실패 복구·재시작을 검사한다. macOS 사용자 세션에서 `python3 -B rust/apple/mac_updates.py --test-installer`를 실행하면 Sparkle 설치 도우미가 일회용 앱을 종료 시 교체하고 다시 실행했을 때 새 빌드인지 검증한다. [서비스 검사](Tests/HostSmoke.swift)는 로그인 항목 등록·해제의 중복 호출, 승인 대기와 실패를 대역으로 검사한다.

그래픽 세션에서 수행한다. Developer ID 서명, 공증, 배포 서버를 통한 설치와 재실행, 사용자 로그인 항목 등록, 시스템 위젯 선택 복원은 별도 확인 대상이다.

## iPhone

```sh
(cd rust && rustup target add aarch64-apple-ios aarch64-apple-ios-sim)
python3 -B rust/apple/ios.py
```

기본 빌드에서 `ios-preview-*/device`의 arm64 Release 앱과 확장은 서명하지 않는다. `simulator`의 Debug 앱은 로컬 시뮬레이터용이다. `--simulator-only`는 기기용 Xcode 빌드를 건너뛴다. `--build-only`는 테스트 기기를 만들지 않는다. `--only-testing PhoneUITests` 또는 `--only-testing PhoneTests`로 시험 범위를 좁힐 수 있다.

테스트에는 Xcode에 설치된 iPhone 17 Pro 시뮬레이터 런타임이 필요하다. 스크립트가 전용 기기를 만들어 부팅을 최대 8분 기다린다. 부팅이 실패하거나 시간 제한을 넘기면 이 기기를 삭제하고 새 기기로 한 번 더 시도한다. 각 부팅 기록은 `boot-1.log`, `boot-2.log`에 남긴다. XCTest가 시작된 뒤에는 실패한 검사를 자동으로 재시도하지 않는다. 테스트 후 전용 기기만 정리하며 `.xcresult`에 결과와 합성 화면 캡처를 남긴다. 테스트 실패 시 `live.log`에 이 기기의 확장 실행 로그를 남긴다.

시뮬레이터 UI 테스트는 [합성 응답](Tests/Fixture.swift)과 메모리 저장소를 사용한다. 기기용 앱에는 테스트 응답과 `phone.json`을 넣지 않는다. 별도 푸시 권한을 포함한 서명 빌드에서만 `CODERIM_HAS_PUSH`를 사용한다. 기본 빌드는 APNs 토큰을 요청하지 않는다. 실물 QR 촬영, 기기 잠금 화면, 원격 푸시와 백그라운드 동작은 실기기 확인 항목이다.

### 실기기 시험용 선택 사항

이미 설치된 별도 Apple Development 인증서와 기기용 프로비저닝 프로필 두 개가 있는 경우에만 다음 명령을 사용한다. `TEAM`은 개발팀 ID, `APP_PROFILE_UUID`는 푸시 권한이 있는 시험판 앱 프로필, `LIVE_PROFILE_UUID`는 같은 팀의 확장 프로필이다. 자동 등록·배포는 수행하지 않는다.

```sh
python3 -B rust/apple/ios.py --development-push "$TEAM" "$APP_PROFILE_UUID" "$LIVE_PROFILE_UUID"
```

[프로필 검사](phone_signing.py)는 개발팀, 식별자와 개발용 서명 권한을 대조한다. 앱의 `aps-environment`는 `development`, [시험 릴레이](../apps/relay/wrangler.toml)는 `sandbox`와 동일한 앱 ID를 사용한다. 실기기에서는 이 빌드와 시험용 릴레이로 직접 시작·중지, 잠금·해제, 앱 전경·백그라운드에서의 원격 시작·갱신·만료, 기기 제거 후 전달 중단을 기록한다. 기존 앱과 시험판은 APNs 주제가 다르다. 구·신 프로토콜 호환 검사에서는 실제 푸시 토큰을 교환하지 않는다.

## 공통 경계

[버전 1 헤더](../platform/apple-bridge/include/CodeRimApple.h)와 [Swift 호출부](Shared/Bridge.swift)가 형식과 메모리 소유권을 정의한다. 매 호출마다 핸들을 열고, 빌린 입력 버퍼를 전달하고, 결과를 Swift 소유 데이터로 복사한 뒤 핸들을 해제한다. 취소는 완료된 결과 메모리를 해제하지 않는다. 동시에 열 수 있는 핸들은 64개다. 옵션은 16 KiB, 본문과 결과는 각각 1 MiB까지 허용한다.

- 작업 1은 Rust가 읽은 스냅샷을 위젯 타임라인으로 변환한다.
- 작업 2는 iPhone 한 세션의 사용자 입력, HTTP 응답, 저장 완료를 차례로 처리한다. Swift가 요청 번호로 완료를 보고한다. [Rust 컨트롤러](../crates/mobile/src/controller.rs)가 다음 작업, 실패 복구, 필터, 표시 대상과 실시간 현황 시작 여부를 결정한다.
- 작업 3은 QR 검증, 연결별 요청 준비, 응답 세대 확인과 카드 표시를 처리한다. 실시간 현황에서 늦게 도착한 다른 연결의 응답은 적용하지 않는다.

```sh
cd rust
cargo test --locked -p coderim-apple-bridge -p coderim-mobile --features coderim-mobile/http
```
