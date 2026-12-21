# CodeRim 실기기 검증

공개판 v2.1.41과 마이그레이션 후보를 비교한다. 압축 파일을 풀고 그 안의 `Scripts`가 있는 폴더에서 실행한다. 저장소에서 실행할 때도 루트가 기준이다. Python 3.11 이상과 신뢰할 수 있는 두 빌드를 준비한다. 이 도구는 앱 설치, 업데이트, 결과 업로드, 배포를 하지 않는다.

**평소 사용하는 계정에서는 실행하지 않는다.** 테스트 앱의 창과 메뉴가 열리고 데스크톱 조작이 발생한다. 개인 데이터와 인증 정보가 없는 별도 계정에서 가짜 데이터만 쓴다. 원하는 앱이 이미 실행 중이거나 다른 창이 앞에 있으면 시험을 시작하지 않는다. 빌드 출처, 서명과 해시를 먼저 확인한다. 서명 확인 실패 시 시스템 보호를 해제하지 않는다.

## 먼저 확인할 것

| 목적 | 명령 |
|---|---|
| 23개 조건의 기록 시점과 상태 | `python3 -IB Scripts/rust_migration/release_checks/run.py --status` |
| 한 조건의 남은 작업과 완료 기준, 환경, 근거와 의존성 | `python3 -IB Scripts/rust_migration/release_checks/run.py --gate 5` |
| 앱 실행 없이 사전 절차만 확인 | `python3 -IB Scripts/rust_migration/release_checks/run.py --platform windows-arm64 --plan` |

Windows에서는 `python3` 대신 네이티브 Python을 가리키는 `py -3.11` 또는 `python`을 쓸 수 있다. `--plan`은 앱을 열거나 결과 디렉터리를 만들지 않는다. [23개 조건 원본](gates.json)은 고정 시점의 검토 기록이다. 로컬 검사를 실행해도 이 파일은 변경되지 않는다.

두 앱은 같은 언어, 테마, 해상도, 배율, 전원 조건에서 비교한다. 테스트 시각과 시간대, 화면 배율, OS 빌드, 프로세서, 패키지 해시 및 최초 실행 순서를 별도로 남긴다. 첫 시도 및 느린 표본을 보존한다. 운영 설정이나 데이터베이스를 입력에 넣지 않는다. 결과 경로는 소스와 두 입력 밖의 **아직 없는** 전용 폴더로 지정한다.

## Apple Silicon 및 Intel Mac

두 Mac 모두 로그인한 전용 계정에서 코드 서명을 검증한 Universal 앱 두 개를 사용한다. 공개판은 배포 ZIP의 원본 실행 파일이어야 한다. Xcode 도구와 `sandbox-exec`가 필요하다. 전체 검사와 설정 검사에는 `pkg-config`, libpng, 접근성 및 화면 기록 권한도 필요하다. 계정을 다크 모드로 미리 설정한다. 라이트 모드 비교에는 임시 QA 복사본을 쓴다. 실행 도중 화면을 잠그거나 창을 조작하지 않는다.

Apple Silicon에서는 다음 명령을 쓴다. Intel은 `macos-arm64`를 `macos-x86_64`로 바꾼다. 플랫폼을 생략하면 네이티브 Python의 아키텍처로 자동 선택한다.

```sh
python3 -IB Scripts/rust_migration/release_checks/run.py --platform macos-arm64 --isolated-desktop \
  --reference "$HOME/QA/public/CodeRim.app" --candidate "$HOME/QA/candidate/CodeRim.app" \
  --output "$HOME/CodeRim-Mac-results"
```

- 최초·재실행 순서를 교차한 6쌍의 노치 표시 시간, 앱별 45초 준비 후 90초씩 3회 유휴 CPU·메모리와 깨우기 결과를 남긴다. 에너지 카운터 0은 배터리 개선 증거에서 제외한다.
- 임시 데이터베이스의 스키마 18 롤백, 설정 24쌍, 데이터가 있는 사용량 4쌍, 메뉴의 설정·사용량·종료와 팝업을 비교한다. 각 앱의 첫 팝업을 한 번만 녹화한다. 녹화 전후에 같은 앱의 같은 창이 같은 위치와 크기를 유지하고 두 앱의 위치·크기와 모든 픽셀이 일치해야 한다. 실패하면 `menu.json`과 `menu/`의 원본을 함께 확인한다. 일반 창과 작은 창의 라이트·다크 모드에서 전체 픽셀, 반복 캡처와 접근성 트리를 확인한다.
- 복구 알림까지 점검하려면 같은 명령에 `--repo "$HOME/QA/migration" --package-bridge "$HOME/QA/libcoderim_accounting_bridge.a" "$BRIDGE_SHA256"`를 붙인다. 후보와 일치하는 소스, Git에 보존된 공개판 커밋과 후보 패키지 빌드에서 별도로 확인한 라이브러리 SHA-256이 필요하다. 임시 앱에 구성한 두 소스의 복구 알림을 비교한다. 실제 업데이트나 사용자의 앱 재시작은 수행하지 않는다.
- 복구 알림은 기본적으로 공개판부터 연다. Intel에서 후보를 먼저 열었을 때의 지연을 재현하려면 위 복구 명령에 `--recovery-first candidate`를 붙인다. `recovery.json`에 실행 순서와 두 아이콘의 SHA-256을 기록한다. 45초가 지나면 해당 앱을 실패로 기록한다. Intel에서 시간 초과가 발생하면 두 앱 시험이 끝난 뒤 별도 알림 초기화를 5초 동안 관찰한다. 이 결과와 호출 경로의 주요 모듈 이름은 원인 분석에만 쓴다. 원본 스택과 식별자는 보고서에 넣지 않는다.
- Intel의 복구 시한과 정보 창 정지, 메뉴의 첫 열기·유지·반대 순서, 애니메이션과 실사용 키보드 동작은 기존 필수 검사를 병행한다. 먼저 연 창만 달라도 원본 전체 차이를 남긴다.

### 설정 또는 복구 알림만 다시 확인하기

`--repo`에는 이 키트와 같은 검증 코드를 가진 체크아웃을 지정한다. 설정·복구 도구를 실행하기 전과 후에 해당 파일들의 SHA-256을 키트와 대조한다. 복구 검사는 `Later` 클릭 후 알림이 닫히고 교체한 파일과 재시작 필요 상태가 유지되는지 양쪽에서 확인한다. 검사 파일의 지문은 `report.json`에, 복구 프로브가 확인한 지문은 `recovery.json`의 `observerSHA256`에도 남긴다. 앱과 브리지가 동일한 검증 빌드에서 나왔는지는 해당 빌드의 보관 기록과 대조한다.

기본 명령은 전체 검사를 수행한다. Intel에서 순서에 따른 차이를 좁혀 볼 때는 아래처럼 검사 범위를 선택한다. Apple Silicon에서는 `--platform macos-arm64`를 쓴다. 두 입력은 위와 같은 서명된 Universal 앱이다. 각 실행에 새 출력 폴더를 쓰고 첫 실패와 원본을 보관한다.

```sh
python3 -IB Scripts/rust_migration/release_checks/run.py --platform macos-x86_64 --plan --mac-only settings --settings-first candidate
python3 -IB Scripts/rust_migration/release_checks/run.py --platform macos-x86_64 --isolated-desktop \
  --reference "$HOME/QA/public/CodeRim.app" --candidate "$HOME/QA/candidate/CodeRim.app" \
  --mac-only settings --settings-first candidate --output "$HOME/CodeRim-settings-candidate-first"

python3 -IB Scripts/rust_migration/release_checks/run.py --platform macos-x86_64 --plan --mac-only recovery --recovery-first candidate
python3 -IB Scripts/rust_migration/release_checks/run.py --platform macos-x86_64 --isolated-desktop \
  --reference "$HOME/QA/public/CodeRim.app" --candidate "$HOME/QA/candidate/CodeRim.app" \
  --mac-only recovery --recovery-first candidate --repo "$HOME/QA/migration" \
  --package-bridge "$HOME/QA/libcoderim_accounting_bridge.a" "${BRIDGE_SHA256:?}" \
  --output "$HOME/CodeRim-recovery-candidate-first"
```

- `--mac-only settings`는 설정 24쌍과 합성 이력이 있는 사용량 4쌍을 모두 검사한다. 접근성·화면 기록 권한, 반복 캡처, 픽셀과 접근성 트리 판정은 전체 검사와 같다. 순서를 생략하면 각 검사에서 공개판 다크·라이트, 후보 다크·라이트 순으로 진행한다.
- 전체 또는 설정 검사에서 `--settings-first candidate`를 지정하면 다크에서 후보 → 공개판, 라이트에서 공개판 → 후보 순이다. `reference`를 지정하면 두 순서가 바뀐다. CI에서는 임의로 순서를 지정할 수 없다. 두 폴더 `settings/`와 `populated/`의 `capture.json` 및 `comparison.json`에서 `sessionOrder`를 대조한다. 실패하면 해당 로그, `captureFailures`, 생성된 경우 `comparison-incomplete.json`도 확인한다.
- `--mac-only recovery`는 두 임시 복구 알림만 확인한다. 실행 전 후보 빌드에서 독립 확인한 SHA-256을 `BRIDGE_SHA256`에 설정한다. 실제 실행에는 `--package-bridge`가 필요하다. `--recovery-first published`가 기본이다. `recovery.json`에서 `recoveryOrder`, `complete`, `errors`, `timedOut`을 확인한다.
- 선택한 검사와 관계없는 필수 항목은 `report.json`에 `UNVERIFIED`로 남는다. 선택한 검사가 모두 통과해도 종료 코드는 3이다. 실패는 1, 차단은 2가 우선한다. 두 실행의 결과를 합쳐 전체 검사 통과로 처리하지 않는다.

## Windows 11 x64 및 ARM64

**폐기 가능한 빈 Windows 프로필**을 사용한다. 기존 네이티브 검사는 HKCU 자동 시작 등록을 잠시 변경하고 복구한다. 중단되면 이 프로필을 재사용하지 않는다. Explorer 작업 표시줄이 보이는 잠금 해제 세션에서 초기 설정과 알림을 정리한다. 화면에 다른 사람의 정보가 없어야 한다. 앱을 관리자 권한으로 실행할 필요가 없다.

각 아키텍처용 [공개판 v2.1.41](https://github.com/dlfkdLR/CodeRim/releases/tag/v2.1.41)과 후보의 ZIP 전체를 서로 다른 폴더에 푼다. 도구는 실행 전에 공개판 파일 17개의 상대 경로와 SHA-256을 공식 ZIP의 목록과 대조한다. 업데이트 프로그램이 없거나 다른 빌드가 섞이면 검사를 중단한다. 후보의 패키지 내부 지문과 배포자 서명 검증은 별개다. 아래 경로는 `CodeRim.exe`가 있는 폴더를 가리킨다. 예시는 ARM64용이다. x64에서는 `windows-x64`를 쓴다. 네이티브 Python으로 플랫폼을 자동 선택해도 된다.

```powershell
py -3.11 -IB Scripts/rust_migration/release_checks/run.py --platform windows-arm64 --isolated-desktop `
  --reference C:\QA\public --candidate C:\QA\candidate --output C:\QA\results `
  --repo C:\QA\migration --reference-source C:\QA\v2.1.41
```

- 마지막 두 인자는 트레이 검사용이다. Git과 네이티브 .NET 10 SDK, 수정되지 않은 후보 체크아웃과 공개판 `14c332b30fd35cd266b40a4f9384b4b065b63707` 체크아웃이 필요하다. 패키지와 체크아웃은 분리한다. 두 옵션을 빼면 패키지 검사는 진행하고 소스 트레이 검사는 차단 상태로 남는다.
- 트레이 빌드는 키트 루트의 `packages`에 있는 NuGet 파일 13개를 임시 폴더로 복사하고 고정 지문을 확인한다. 저장소에서 직접 실행할 때는 먼저 PowerShell에서 `$env:CODERIM_TRAY_FEED = 'C:\QA\kit\packages'`로 로컬 경로를 지정한다. 파일이 누락되거나 바뀌면 트레이 빌드를 시작하지 않는다. 결과 폴더는 이 경로 밖에 둔다.
- 임시 복사본의 기본 기능 검사로 명령과 설정 기록, 렌더링 PNG 20쌍, 후보 창 10개의 클라이언트 영역 전체를 확인한다. Windows가 보고한 클라이언트 영역이 가상 화면 안에 있고 캡처 좌표와 크기, 실제 PNG 크기, 앞뒤 소유권 검사와 픽셀 대조가 모두 일치해야 한다. WPF에서 요청한 창 크기는 테두리와 배율 때문에 다를 수 있다. PNG는 청크 길이·CRC·압축 스트림의 끝과 각 픽셀 행까지 검사하고, 파일 바이트가 다르면 동일하다고 판정하지 않는다. 실제 RGB 비교는 네이티브 캡처 검사가 담당한다. 소스 검사는 양쪽 알림 영역 등록·해제와 메뉴 명령을 5회씩 확인한다. 독립 Win32 대조 실패나 다른 창에 가려진 영역을 통과로 바꾸지 않는다.
- CPU 시간, 최고 작업 집합과 첫 창이 관측되기까지의 시간은 검사 모드의 단일 프로세스 측정이다. 일반 시작 시간, 장기 유휴 사용량과 배터리 판정에는 별도 실측이 필요하다.
- 계정 이력, 노치 네 방향과 설정 창 다섯 상태에서 공개판과 후보의 WPF 원본 PNG 10쌍을 별도로 비교한다. 후보 창에서 Windows가 그림을 반환한 경우 `*.screen.hwnd.png`도 보관한다. 이 그림은 화면 배율이나 잘린 영역에 따라 WPF와 크기가 다를 수 있다. 두 종류의 그림 모두 실제 화면 판정을 대신할 수 없다. `*.screen.png`는 후보의 전체 화면 대조와 창 소유권 검사를 통과한 경우에만 남긴다.
- 26쌍의 실제 데스크톱과 합성 창 대조는 아래에서 별도로 실행한다. 로컬에서는 두 앱의 동일한 해상도·DPI에서 계정 이력, 설정 크기별 화면, 공급자 연결과 분석 목록을 직접 대조하고 트레이 마우스·키보드 동작, 재시작, 가림 여부와 원본 캡처를 남긴다. 설치·업데이트·롤백은 별도 시험 환경에서 검증한다.

### Windows 실기기에서 WPF 26쌍만 비교

네트워크를 모두 끊은 전용 시험 PC의 새 표준 사용자 계정에서 실행한다. 로그인 정보, 개인 파일, 알림, 다른 창이 없어야 한다. 로컬 모니터를 잠금 해제하고 포인터를 창 밖에 둔다. 원격 세션, 관리자 계정, CI 환경 변수와의 혼용은 지원하지 않는다. 검사 중 다른 앱을 사용하지 않는다. 창 소유권 확인과 화면 읽기 사이에 화면이 바뀔 수 있다.

Python 3.11 이상과 네이티브 Git·.NET 10 SDK·Desktop Runtime을 설치한다. 도구는 `%ProgramFiles%\Git\cmd\git.exe`와 `%ProgramFiles%\dotnet\dotnet.exe`를 직접 사용한다. 공개판과 후보의 전체 패키지를 위와 같이 준비한다. 신뢰한 완전한 저장소에서 공개판 커밋과 검토할 후보 커밋을 모두 읽을 수 있어야 한다. 아래 `<검토한_후보_커밋>` 자리에 검토 기록과 대조한 40자리 전체 커밋 ID를 입력한다. 지정 커밋은 저장소의 HEAD와 일치해야 한다. 빌드에는 Git이 보관한 파일만 쓴다. 빌드 스크립트와 후보 DLL도 실행되므로 출처 확인이 필요하다.

```powershell
py -3.11 -IB Scripts/rust_migration/release_checks/run.py --platform windows-arm64 --isolated-desktop `
  --repo C:\QA\migration --reference C:\QA\public --candidate C:\QA\candidate `
  --wpf-only <검토한_후보_커밋> C:\QA\packages --output C:\QA\pairs
```

검증 키트의 `packages`는 SDK 10.0.401로 확인한 NuGet 파일 13개만 담는다. 각 파일의 SHA-256을 소문자 파일명으로 정렬한 목록을 `windows_pair.py`의 고정 지문과 비교한다. 다른 SDK가 추가 팩을 요구하면 복원을 중단하고 누락된 의존성을 검토한다. 네트워크를 켜거나 검사 기준을 수정하지 않는다. 입력과 출력은 모두 로컬 고정 디스크의 별도 경로를 사용한다.

이 명령은 설치본을 실행하거나 자동 시작 등록을 바꾸지 않는다. 임시 사본에 합성 데이터를 넣고 계정 전환·설정·분석 경로와 창 26쌍의 전체 픽셀을 검사한다. `pairs.json`에는 경로별 첫 창 준비 신호까지의 시간, 누적 CPU, 현재·최고 작업 집합과 화면 비교 결과를 담는다. 시간은 50ms 간격의 신호 관측값이다. 일반 앱의 첫 화면 시간은 별도 실측한다. 소유권과 모든 비교를 통과하면 검증된 합성 창 PNG 12개를 보관한다. 직접 읽은 데스크톱 원본은 저장하지 않는다. 실패하면 남은 부분 결과를 그대로 보존한다. 이 실행은 다른 패키지·트레이·설치 검사와 GitHub Actions 결과를 대체하지 않는다. 종료 코드 3은 출시 범위 미검증을 뜻한다.

## 실제 iPhone

[실기기 측정 지침과 입력 양식](IPHONE.ko.md)을 따른다. 같은 테스트 기기에서 두 빌드를 별도로 기록한다. Mac에서 원본 Instruments 추적, 실행 시점과 첫 표시 프레임, 앱과 Live Activity 확장 각각의 실행 파일 지문, 설치 순서 및 잠금 화면을 포함한 전체 PNG 10쌍 이상을 비교한다. Dynamic Island가 없는 기기의 잠금 화면 결과는 유지하며, 축소·확장 검증은 지원 기기에서 별도로 진행한다.

```sh
python3 -IB Scripts/rust_migration/release_checks/run.py --platform iphone \
  --reference "$WORK/published" --candidate "$WORK/candidate" --output "$WORK/results-iphone"
```

시뮬레이터 결과는 실기기 증거로 받을 수 없다. 실행 시간은 프레임 차이로 계산한다. CPU와 메모리는 원본 추적에서 직접 판독하므로 독립 대조가 필요하다.

## 결과 확인

`report.json`의 `results.checks`에 실패, 차단 및 남은 작업이 기록된다. 한 항목의 성공으로 전체 출시 조건을 닫지 않는다. 결과 폴더의 파일이 달라지거나 누락됐는지 다음 명령으로 확인한다.

```sh
python3 -IB Scripts/rust_migration/release_checks/run.py --verify "$HOME/CodeRim-Mac-results"
```

| 코드 | 의미 |
|---|---|
| 0 | 계획·상태 조회 등 보조 명령 성공 |
| 1 | 검사 실패, 수집 중단 또는 파일 변경 |
| 2 | 입력·환경이 준비되지 않았거나 실행 인자가 잘못됨 |
| 3 | 수집된 결과에 수동 확인 또는 별도 필수 검사가 남음 |

여러 상태가 있으면 실패, 차단, 미검증 순으로 반환한다. `--verify`는 파일·보고서를 대조한 뒤 원래 판정 코드를 반환한다. `report.sha256`과 파일별 SHA-256은 우발적 변경을 찾기 위한 기록이다. 출처·서명과 원본 측정값은 별도로 확인한다. 결과에는 로컬 경로·화면·로그가 포함될 수 있다. 원본은 비공개로 보관하고 공유 전에 내용을 확인한다. 원본을 편집하거나 차이나 미실행을 숨기지 않는다.
