# 기여

[English](CONTRIBUTING.md) · **한국어**

CodeRim은 집계 정확성, 로컬 개인정보, 기본 동작, 기존 [디자인 기준](DESIGN.ko.md)을 유지하는 작고 검토 가능한 변경을 지향합니다.

macOS 앱과 CLI는 [Rust 워크스페이스](rust/README.md)에서 빌드합니다. SwiftUI 위젯과 Apple 서비스 어댑터는 [Apple 빌드](rust/apple/README.md)에 포함됩니다. 이전 macOS 앱과 전용 도구는 [v2.1.41](https://github.com/dlfkdLR/CodeRim/tree/v2.1.41)에서 재현할 수 있습니다.

```sh
python3 -B Scripts/validate_docs.py
python3 -B Tests/Scripts/ci_apple_changes_tests.py
python3 -B Tests/Scripts/ci_required_result_tests.py
python3 -B Scripts/verify_rust.py
Scripts/build_release.sh
```

변경한 영역에 맞는 검사를 실행하세요. CI는 macOS, iOS, Windows의 영향 범위를 따로 확인하고 공통 코드가 바뀌면 관련 플랫폼을 모두 검사합니다. macOS 배포 빌드는 Apple Silicon과 Intel 실행 파일, 위젯과 업데이트용 ZIP을 검증합니다. [서명 및 게시](Documentation/RELEASING.ko.md)는 CI와 분리돼 있습니다.

파서 fixture는 합성 숫자 데이터만 사용합니다. 실제 로그, 프롬프트, 응답, 소스 내용, 터미널 출력, 자격 증명, 개인 경로를 커밋하지 않습니다. 자동 테스트로 활성 계정을 바꾸지 않습니다. 문제·결과 동작, 영향받는 집계·개인정보 계약, 실제 검증을 설명하고 미확인 네이티브·실계정·CI를 구분합니다. 무관한 작업 파일을 보존하고 불필요하게 같은 검사를 반복하지 않습니다.
