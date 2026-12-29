# Rust Preview 후보 검증과 묶음 생성

[packages.py](packages.py)는 다섯 종류의 **새로 빌드한 로컬 후보**를 한 폴더에 모은다. 저장소 루트에서 macOS의 Python 3.9 이상, Node.js와 Xcode가 제공하는 도구로 실행한다. 추가 Python 패키지, Windows 런타임, 네트워크, 계정, 서명 키는 필요하지 않다. 앱을 실행하거나 설치·서명·게시하지 않는다.

## 1. 빌드 전에 소스 기록

```sh
(cd rust && cargo test --locked -p xtask real_checkout_matches_the_package_builders_input_scope)
mkdir -p .build/rust-rewrite
review=$(mktemp -d .build/rust-rewrite/review-XXXXXX)
python3 -B rust/compat/packages.py --snapshot "$review/source.json"
```

이 셸에서 다섯 후보를 빌드한다. 빌드 전 기록을 덮어쓰거나 기존 후보의 출처를 나중에 추정하지 않는다. 소스가 바뀌면 새 기록으로 빌드를 다시 시작한다.

| 변수 | 지정할 입력 폴더 | 필요한 항목 |
| --- | --- | --- |
| `mac` | [전체 macOS 빌드](../apple/README.md)의 `mac-preview-*` | 앱·ZIP·DMG·로컬 Cask·`macos-build.json`·`SHA256SUMS` |
| `windows` | [Windows 후보](../platform/windows/packaging/README.md)의 두 아키텍처를 포함하는 상위 폴더 | `x64/`와 `arm64/` 각각 빌드 기록, portable·msix 레이아웃과 인벤토리, ZIP, `msix-sdk/`의 MSIX·검증 기록, 각 체크섬 |
| `ios` | [iOS 전체 빌드](../apple/README.md)의 `ios-preview-*` | 기기용 Release 앱과 확장, 라이선스 목록, `PhoneTests.xcresult`와 `PhoneUITests.xcresult` |
| `relay` | [릴레이 검증](../apps/relay/README.md)에서 지정한 출력 폴더 | `src/`, `wrangler.toml`, `THIRD-PARTY-NOTICES.txt`, 12개 파일의 `SHA256SUMS` |
| `site` | [웹사이트](../apps/site/README.md)의 `--bundle` 출력 | 정적 페이지 2개, 70개 서비스와 3개 과금 안내, 브라우저용 Wasm 및 기존 사이트 리소스 |

## 2. 각 후보의 실제 경로를 변수에 지정한 후 조립

```sh
python3 -B rust/compat/packages.py \
  --source "$review/source.json" \
  --mac "${mac:?}" --windows "${windows:?}" \
  --ios "${ios:?}" --relay "${relay:?}" --site "${site:?}" \
  --output "$review/packages"

(cd "$review/packages" && shasum -a 256 -c SHA256SUMS)
```

`--source`는 필수다. `--output`은 기존 입력과 분리된 새 경로여야 한다. 임시 디렉터리에서 조립하고 빌드 입력을 재확인한 다음 같은 볼륨의 하드 링크로 새 폴더에 기록한다. 기존 폴더·파일과 심볼릭 링크는 덮어쓰지 않는다. 최종 `SHA256SUMS`가 없거나 검증에 실패했다면 배포용으로 사용하지 않는다.

- `macOS/`에는 원본 바이트를 유지한 범용 ZIP·DMG와 새 DMG를 가리키는 `coderim-preview.rb`를 둔다. 로컬 Cask에만 출력 위치의 절대 파일 URI가 필요하다. 이 파일은 로컬 전용이다. 묶음을 옮기면 원래 위치를 가리키므로 새 위치에서 다시 조립한다.
- `windows/x64/`와 `windows/arm64/`에는 서명 전 ZIP·MSIX를 둔다. 별도 설치가 필요한 MSI는 포함하지 않는다.
- `iOS/`는 서명 전 arm64 기기용 `CodeRimPhone.app`과 실시간 현황 확장의 ZIP이다. 기기 설치에는 별도의 서명과 프로비저닝이 필요하다.
- `relay/`에는 12개 파일과 내부 체크섬 목록을 담은 ZIP을 둔다. APNs 환경은 sandbox이며 외부 배포와 실제 전송 여부는 확인하지 않는다.
- `website/`에는 정적 웹사이트와 Rust 검색 모듈이 들어 있는 ZIP을 둔다. 기존 공개 다운로드는 유지한다.
- `evidence/`에는 저장소 상대 경로를 쓴 소스 기록, 검증한 필드로 구성한 macOS 빌드 기록, Windows 인벤토리를 둔다. 원본 XCResult, 기기 식별자, 절대 빌드 경로, 앱 설정과 로그는 증빙에 넣지 않는다.
- `manifest.json`에는 버전·출처·대상·한계, 플랫폼별 확인 결과, iOS 테스트 건수, 산출물별 크기와 해시를 남긴다. 최상위 `SHA256SUMS`는 자기 자신을 제외한 모든 파일과 `manifest.json`을 포함한다.

## 검증 기준

**소스**는 Git HEAD에 더해 커밋 전 파일도 확인한다. Cargo 설정·잠금·도구 모음·라이선스 목록, Rust 앱·크레이트·플랫폼 소스와 빌드 및 검증 스크립트, Swift 및 릴레이 어댑터, 계약과 합성 입력, 외부 아이콘·로고·가격·서비스 목록·라이선스·Store 및 iOS 리소스를 읽는다. 파일 내용으로 비교하며 변경 시각, 대상 디렉터리, 성능 측정 JSON과 일반 문서는 제외한다. `rust/crates/mobile/README.md`와 `rust/crates/providers/README.md`는 Rust가 컴파일할 때 읽으므로 추적한다. 공통 입력 6개와 Mac 합성 로그, 이전 릴레이 원본·검사, 두 CLI 회귀 스크립트도 포함한다. 시작할 때와 조립 직후에 현재 입력과 스냅숏이 일치해야 한다. 이 검사는 해당 시점의 일관성을 확인한다. 소스 기록 자체에 서명이 없고 모든 생산자가 입력 목록을 내보내는 것은 아니므로, 독립적인 재현 빌드나 발행자 인증을 입증하지는 않는다.

**macOS**는 생성 시점의 4개 해시, 워크스페이스 버전과 빌드 번호, HEAD·개별 입력·입력 목록 해시, 앱과 위젯의 식별자, 실행 파일·CLI·Claude 브리지·위젯·호스트 라이브러리의 arm64 및 x86_64 슬라이스와 임시 서명을 확인한다. Sparkle 고정 해시, 가격·로고·고지, 자동 업데이트 비활성화도 확인한다. ZIP과 읽기 전용으로 탑재한 DMG의 앱 파일·링크·실행 권한을 원본과 대조한다. Developer ID 서명과 공증은 포함되지 않는다.

**Windows**는 아키텍처별 인벤토리와 실제 파일을 대조한다. 네이티브 PE 형식·머신·GUI/콘솔·서명 및 CLR 헤더, GUI와 업데이트 도우미의 버전 리소스, CLI·Claude 브리지·실행 별칭·로고·가격·라이선스와 허용 파일 목록을 확인한다. MSIX는 Store용 구성과 로컬 시험 ID를 검사하고 모든 64 KiB 블록을 다시 해시한다. MSI 레이아웃이 있으면 파일 일치 여부만 확인한다. Windows 실행, 복구, 설치·제거, 게시자 서명, Store 승인은 별도 시험이다.

**iOS**는 기기용 Mach-O와 서명 부재, 앱 및 확장 버전·리소스·라이선스를 확인한다. 두 시뮬레이터 시험 묶음의 테스트 이름과 개수가 현재 Swift 소스와 같고 실패·생략·예상 실패가 모두 0이어야 한다. **릴레이**는 12개 입력의 체크섬, 현재 Worker 어댑터와 설정, iOS 번들 ID, Wasm 헤더와 고지를 확인한다.

## 해시와 로컬 테스트

일반 파일과 아카이브 해시는 파일 원본의 SHA-256을 소문자 16진수로 표기한다. MSIX 블록 해시는 압축 해제한 블록의 SHA-256을 Base64로 대조한다. `sourceDigest`는 자기 필드가 없는 소스 기록을 키 정렬·ASCII 이스케이프·공백 없는 JSON으로 직렬화해 해시한다. `appTreeDigest`에는 앱 상대 경로, 크기, 내용 해시, 실행 여부 또는 링크 여부를 같은 방식으로 기록한다. macOS의 `inputDigest`는 원본 빌더와 동일하게 `json.dumps(inputs, sort_keys=True)`의 기본 공백을 유지한다. `inputChecksums`는 원본 Cask와 빌드 기록의 해시이며, URI를 바꾼 출력 Cask와 정규화한 증빙의 해시는 최종 목록에서 확인한다.

```sh
python3 -B -m unittest rust.compat.test_packages
```

테스트는 임시 폴더의 합성 파일과 모의 도구 결과를 사용한다. 이전 후보는 각 항목의 단독 점검에 활용할 수 있으며 최신 입력 또는 시험 목록과 맞지 않는 후보는 조립 단계에서 거부된다.
