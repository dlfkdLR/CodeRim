# Windows 2.1.41 합성 기준 자료

분기점 `6ae4bb71`의 Windows .NET 코드에 테스트 이벤트만 넣었다. 기간은 **2026-01-15 12:00 UTC**, 주 시작은 월요일이다. 단가표는 같은 커밋의 [pricing.json](../../../../Windows/src/CodeRim.Core/Resources/pricing.json)이다. 여기에 비용 추정 결과를 저장하지 않는다.

| 입력과 결과 | 생성한 코드 | 검증 대상 |
|---|---|---|
| [usage.sql](usage.sql) | [UsageRepository](../../../../Windows/src/CodeRim.Core/Services/UsageRepository.cs)의 `Merge → Clear → Merge`로 만든 SQLite DB를 SQL로 덤프하고 `user_version = 2`를 명시 | 두 서비스, 원본이 사라진 이벤트 6개, 삭제 경계, 제외 ID 2개, 이미지 5장, 상하위 관계, 부분 집계, 프로젝트와 가격 구간 |
| [snapshot.json](snapshot.json) | [UsageAggregation.Aggregate](../../../../Windows/src/CodeRim.UsageCore/Services/UsageAggregation.cs)와 [CompanionFile.Local, Write](../../../../Windows/src/CodeRim.Core/Services/CompanionFile.cs) | 파일 스키마 1, 로컬 집계, 인증 필요, 공개 한도, 재시작 캐시, 표시 전용 가상 신원, 비활성 서비스 |
| [usage-today.json](usage-today.json) | [기존 CLI](../../../../Windows/src/CodeRim.CLI/Program.cs)의 `usage --period today --format json --snapshot snapshot.json` | 기준 시각이 지난 뒤의 오래됨 표시, 부분 상태 유지, 표시용 한도만 공개 |

DB의 `input`에는 읽은 캐시와 쓴 캐시가 빠져 있다. 파일의 `inputTokens`에는 둘 다 포함된다. `written` 미상은 0으로 바꾸지 않는다. 날짜는 Unix 밀리초다.

| 서비스 | 오늘 | 이번 주 | 이번 달 | 전체 | 기타 |
|---|---:|---:|---:|---:|---|
| Codex | 1,200 | 1,350 | 1,760 | 1,780 | 오늘 순입력 600, 캐시 읽기 400, 출력 200 |
| Claude | 206 | 206 | 206 | 206 | 순입력 115, 캐시 읽기 11, 쓰기 14, 출력 66, 수정된 이벤트 1개 |

## 재현

저장소 루트에서 실행한다. 검사기는 임시 DB와 합성 파일만 사용한다. 마지막 인수로 새 Windows CLI 또는 Windows 형식으로 실행할 명령 전체를 전달해 같은 8가지 검사를 반복할 수 있다. 텍스트 검사는 날짜와 숫자 구분자의 지역 설정 차이를 허용한다.

```sh
python3 -B rust/compat/baseline/windows/check.py
python3 -B rust/compat/baseline/windows/check.py rust/target/release/coderim-preview --profile windows
dotnet build Windows/src/CodeRim.CLI/CodeRim.CLI.csproj -c Release
python3 -B rust/compat/baseline/windows/check.py dotnet Windows/src/CodeRim.CLI/bin/Release/net10.0/CodeRimCLI.dll
python3 -B Windows/tests/cli_regression_tests.py dotnet Windows/src/CodeRim.CLI/bin/Release/net10.0/CodeRimCLI.dll
dotnet run -c Release --project Windows/tests/CodeRim.UsageCore.Tests
dotnet run -c Release --project Windows/tests/CodeRim.Core.Tests
```

마이그레이션 테스트에서는 빈 임시 DB에 `usage.sql` 전체를 한 번 실행한다. 원본의 `PRAGMA user_version`과 논리적 내용을 이전 전후에 비교한다. 실제 설치 경로로 복사하지 않는다.

## 확인 범위

2026-12-28에 macOS arm64, SHA-512를 확인한 임시 .NET SDK 10.0.405, 분리한 소스·홈·데이터·임시 경로에서 기존 Windows 코드의 이식 가능한 부분을 실행했다. CLI Release 빌드는 경고·오류 0건이었다. 이 디렉터리의 검사 8개, 기존 CLI 회귀 7개 묶음, UsageCore 34개가 통과했다.

Core 4,620개는 첫 실행에 통과 4,570개, 실패 1개, 건너뜀 49개였다. 임시 경로에 연속 구분자가 들어가 `ActivityIdentityMatchesTheImporterForMetadataAndFilenameFallback`의 UUID 없는 파일에서 해시가 달랐다. 수집기는 전체 경로를 정규화하고 활동 판독기는 인수 그대로 써서 발생한 차이다. 같은 바이너리에서 임시 경로를 실제 경로로 정규화해 전체 재검사한 결과 통과 4,571개, 실패 0개, 건너뜀 49개였다. Rust 수집과 활동 처리에서는 같은 경로 규칙으로 비교해야 한다.

건너뜀 49개는 Windows 전용 파일·디렉터리 보호, 교체, 공유, 설치·업데이트, 프로세스·핸들 검사다. Windows 11 x64와 ARM64 각각에서 위 검사를 다시 실행하고 [네이티브 검사](../../../../Windows/Scripts/test-native.ps1)와 [설치 검사](../../../../Windows/Scripts/test-installer.ps1)를 격리한 Windows 설치 환경에서 별도로 확인해야 한다. 이식 가능한 테스트를 실행한 것으로 실제 Windows 기기 결과를 대체하지 않는다.

## 수집 성능 대조

[기존 수집기 어댑터](Collector.cs)는 2.1.41의 `UsageScanner.Scan`, `UsageRepository.Merge`, `UsageAggregation.Aggregate`를 호출한다. 기존 테스트 어셈블리 이름은 기준 시각을 지정할 수 있는 내부 메서드를 사용하기 위해서만 쓴다. 제품 빌드에 포함하지 않는다. 기존 앱의 `ContentVersion` 캐시 규칙을 따라 변경이 없을 때는 다시 저장하지 않는다.

[비교기](compare.py)가 [Mac과 공유하는 입력 생성기](../macos/benchmark.py)로 1만·10만 건을 만들고 Swift 원본 표본의 SHA-256과 대조한다. 두 실행 파일은 매회 새 프로세스와 새 DB를 사용하며 순서를 번갈아 바꾼다. [Rust 수집기](../../../crates/storage/examples/collect.rs)와 기존 수집기 모두 초기 수집, 같은 파일 재검사, 한 줄 추가를 실행하고 매번 일·주·월·전체 합계를 확인한다. 마지막에는 두 DB를 읽기 전용으로 다시 열고 v2의 순입력을 캐시 포함 입력으로 변환해 전체 행 수와 합계를 대조한다.

Windows 11 x64 및 ARM64에서 각 아키텍처에 맞는 PowerShell 7.2 이상, .NET 10 SDK, MSVC Rust와 Python 3을 사용한다. 저장소 루트에서 다음을 실행한다. ARM64에서는 `-Architecture arm64`와 별도 출력 경로를 사용한다. 설치, 네트워크 계정, 실제 로그가 필요 없다.

```powershell
& rust/platform/windows/packaging/test-collector.ps1 -Architecture x64 -Output "$env:RUNNER_TEMP/collector-x64"
```

보고서 `collector.json`과 체크섬만 CI에 보관한다. 운영체제, 아키텍처, 실행 파일과 원본 DLL의 해시, 각 크기별 다섯 표본, 중앙값과 범위를 포함한다. 메모리는 프로세스 전체의 최대 사용량이다. 읽은 바이트 수는 로그 파싱과 검증을 위한 논리량이며 OS의 디스크 I/O는 따로 측정해야 한다. 이전 구현은 시험 중 동시 쓰기가 없는 단일 파일에서 `ContentVersion`이 달라지면 전체 길이만큼 파싱한다. 동일한 파일은 두 구현 모두 새로 읽지 않는다. 한 줄 추가 시 Rust는 285바이트 또는 289바이트를 파싱하고 기존 접두부 2,821,263바이트 또는 28,611,267바이트를 별도로 검증한다.

### macOS에서 이식 가능한 부분만 측정한 결과

2026-12-28에 두 릴리스 수집기를 같은 arm64 Mac에서 다섯 번씩 두 차례 대조했다. [두 번째 실행 원시 표본](collector-macos-arm64.json)의 중앙값은 다음과 같다. 다른 빌드가 함께 실행된 상태라 시간의 편차가 크다. 실제 Windows 기준 수치, UI 첫 표시 및 10분 유휴 CPU·깨우기 검사는 별도다.

| 이벤트 | 수집기 | 최초 ms | 재검사 ms | 추가 ms | 최대 메모리 MiB |
|---:|---|---:|---:|---:|---:|
| 10,000 | .NET 2.1.41 | 701.394 | 3.313 | 479.322 | 80.4 |
| 10,000 | Rust | 163.773 | 0.181 | 10.719 | 10.3 |
| 100,000 | .NET 2.1.41 | 8,694.186 | 49.289 | 2,356.135 | 244.4 |
| 100,000 | Rust | 2,427.129 | 0.176 | 91.767 | 20.0 |
