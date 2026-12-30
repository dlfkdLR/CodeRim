# CodeRim 빌드와 릴리스

[English](RELEASING.md) · **한국어**

## macOS Rust 시험판

[기여 안내](../CONTRIBUTING.ko.md)의 검사를 실행하세요. 이전 macOS 앱과 기존 서명 절차는 [v2.1.41 기록](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Documentation/RELEASING.ko.md)에 있습니다. Windows와 iPhone은 별도로 배포합니다.

첫 명령이 출력한 새 빌드 폴더를 WORK로 지정하세요. 마지막 명령만 Rust 전용 키체인 서명 계정을 사용합니다. 자세한 절차는 [빌드 가이드](../rust/apple/README.md)를 참고하세요.

```sh
Scripts/build_release.sh --test-homebrew
python3 -B rust/apple/mac_appcast.py --check-only "$WORK"
Scripts/verify_license_notices.sh "$WORK/CodeRim Preview.app"
python3 -B rust/apple/mac_updates.py --test-installer
python3 -B rust/apple/mac_appcast.py "$WORK"
```

1. Cargo 버전과 잠금 파일, 두 언어의 사용 안내와 웹사이트 출력을 맞추세요. 더 높은 빌드 번호를 사용하고 검증한 커밋에 새 태그를 붙이세요.
2. GitHub 시험판 초안에 Universal ZIP, DMG, 서명된 XML과 세 파일의 SHA-256 목록을 올리세요. 업로드된 해시를 확인하고 정식 최신 버전으로 지정하지 않고 게시하세요. 로컬 Cask나 빌드 디렉터리는 올리지 마세요.
3. 로그인 없이 세 파일을 내려받아 서명과 해시를 확인하세요. update-feed 브랜치에는 preview/appcast.xml만 그대로 추가하거나 갱신하세요. 기존 appcast.xml은 유지하고 강제 푸시를 사용하지 마세요.
4. 이전 Rust 버전에서 자동 확인과 종료 시 설치를 검증하고 재실행 후 공개 ZIP의 앱과 비교하세요. Sparkle 서명과 Apple 공증은 별개입니다. 현재 시험판에는 Developer ID 서명과 공증이 없습니다.

## Windows 릴리스

Windows MSI 버전은 macOS DMG와 독립적으로 올라갈 수 있습니다. 실제 공개 파일로 플랫폼별 링크를 갱신합니다. GitHub 전체 최신 릴리스는 macOS 버전의 기준이 아닙니다. x64·ARM64 설치 파일을 별도로 패키징·검사합니다. MSI 서명·manifest는 고정 Ed25519 업데이트 신뢰를 쓰며 Authenticode 게시자 서명은 별개입니다. [Windows 패키징·복구](WINDOWS.ko.md#updates)를 참고합니다.

## Microsoft Store (무료 서명)

Store 패키지는 인증서를 사지 않고도 "알 수 없는 게시자" 경고를 없애고, 스마트 앱 컨트롤이 서명 없는 MSI를 막는 PC에도 설치됩니다. 인증을 통과하면 Microsoft가 패키지에 서명합니다.

1. [Partner Center](https://partner.microsoft.com/dashboard/registration)에서 무료 개인 개발자 계정을 만들고 본인 확인을 마칩니다.
2. **앱 및 게임 → 새 제품 → MSIX 또는 PWA 앱**에서 이름 **CodeRim**을 예약합니다.
3. **제품 관리 → 제품 ID**의 *Package/Identity/Name*, *Package/Identity/Publisher*, *Package/Properties/PublisherDisplayName*을 `Windows/Installer/Store/store-identity.json`에 넣습니다.
4. Windows 워크플로가 통과하면 `CodeRim-Windows-Store` 아티팩트를 받아 `CodeRim-Windows-<버전>.msixbundle`을 새 제출에 올립니다. CI는 테스트 서명한 사본을 x64·ARM64에 설치해 별칭을 확인하고 패키지 UI 활성화를 시도한 뒤 제거합니다. 라이선스 서비스가 활성화를 허용하지 않는 러너는 그 제한을 기록하며 인증 과정은 별도 검사입니다.
5. **제출 옵션 → 제한된 기능**에 다음과 같이 설명합니다. *runFullTrust* — 데스크톱 WPF 앱. *unvirtualizedResources* — 모니터링하는 CLI 도구의 설정(예: Claude Code 상태줄)을 읽고 고치며, MSI 설치와 마찬가지로 자체 CLI와 데이터 폴더를 공유합니다.
6. 개인정보 처리방침 URL은 `https://github.com/dlfkdLR/CodeRim/blob/main/docs/privacy.md`, 범주는 개발자 도구, 무료로 지정합니다.

Store 버전은 앱 내 MSI 업데이트를 실행하지 않습니다. 이후 버전은 번들을 새로 제출합니다.

## Rollback

승인된 범위에서 문제 릴리스를 철회하고 이전 서명 appcast를 복원하며 데이터베이스 호환성을 설명합니다. 공개된 이전 버전을 재빌드하거나 태그를 이동하지 않고 새 패치를 만듭니다. 릴리스·push·병합·tap 기록·설치·배포는 각각 사용자 승인 범위 안에서 진행합니다.
