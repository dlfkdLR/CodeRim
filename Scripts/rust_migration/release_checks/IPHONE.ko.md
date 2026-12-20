# 실제 iPhone에서 두 빌드 비교하기

이 절차는 사람이 기기에서 측정하고 Mac에서 원본을 비교한다. 비교 도구는 iPhone을 검색하거나 앱을 설치·실행·종료하지 않는다. 준비된 테스트 빌드나 원본이 없으면 해당 항목을 미검증으로 남긴다.

## 준비

- 두 빌드의 앱 ID가 모두 `dev.coderim.mobile`이므로 같은 기기에 나란히 설치할 수 없다. 시험 담당자가 같은 날 같은 테스트 기기와 iOS에 각각의 서명본을 순서대로 준비할 수 있어야 한다. 한 빌드의 원본을 모두 보관한 뒤 승인된 시험 절차로 다음 빌드를 준비한다. 기존에 같은 조건에서 수집한 원본도 사용할 수 있다. 기준은 데스크톱 v2.1.41 태그의 iOS 소스다. 내부 TestFlight 테스트 빌드를 사용할 때도 해당 소스로 만든 빌드인지 확인한다. 앱과 확장이 모두 같은 버전·빌드 번호를 쓸 수 있어 번호만으로는 구분할 수 없다. 두 번째 빌드를 준비할 수 없거나 이전 실행이 합성 데이터와 초기 상태를 바꿨으면 비교를 보류한다. 계정, 키체인, 페어링, 알림 설정을 변경하거나 다른 프로세스를 강제 종료하지 않는다.
- 합성 기기 두 대와 테스트 전용 공급자, Live Activity가 준비된 환경만 사용한다. 개인 기기, 실계정, 실제 페어링 링크·QR, 사용자 이름, 메시지 및 알림이 보이는 화면은 수집하지 않는다. 개인정보가 섞이면 원본을 가리거나 잘라 쓰지 말고 검증을 보류한다. 테스트 중 연결 해제는 확인창에서 취소한다.
- Xcode의 Instruments와 `xctrace`, Python 3.11 이상, `cc`, `pkg-config`, `libpng`가 있는 Mac에서 실행한다. 도구는 저장소의 `ui_comparison/decode_rgba.c`와 `pixels.py`를 쓴다. 신뢰하는 저장소와 직접 측정한 추적 파일만 사용한다.
- 두 입력은 서로 다른 비공개 디렉터리다. 아래 예시는 저장소 루트에서 실행하며 `WORK`는 로컬 전용 경로다. 기기 식별자는 입력이나 보고서에 적지 않는다.

```sh
umask 077
WORK="$(mktemp -d "$HOME/CodeRim-iphone.XXXXXXXX")"
mkdir "$WORK/published" "$WORK/candidate"
mkdir "$WORK/published/screens" "$WORK/published/runs"
mkdir "$WORK/candidate/screens" "$WORK/candidate/runs"
python3 -IB Scripts/rust_migration/release_checks/run.py --platform iphone --plan
/usr/bin/xctrace list templates
pkg-config --modversion libpng
```

## 실행 및 기록

1. 두 빌드에 같은 프로토콜을 적용한다. 합성 데이터, 언어, 글자 크기, 테마, 화면 방향, 네트워크, 전원·발열 조건, 조작 순서와 시간, 실행 종류, 촬영 속도, 반복 수를 `$WORK/protocol.txt`에 먼저 기록한다. 첫 시도와 모든 반복을 포함한다. 다른 날짜나 다른 기기의 자료를 합치지 않는다. 실행 종류가 다르면 별도 세트로 남긴다.
2. 최초 실행은 프로세스가 자연스럽게 실행되지 않은 상태에서만 측정한다. 이미 실행 중이면 종료하지 말고 최초 실행 측정을 보류한다. 테스트 화면만 보이는 고정 프레임률 외부 카메라로 아이콘을 누르는 순간부터 첫 화면의 조작 대상이 표시될 때까지 촬영한다. 원본 영상은 `$WORK`에 별도 보관한다. 첫 접촉과 동일 조작 대상이 처음 보이는 프레임 번호, 초당 프레임 수를 기록한다. 이 값은 시각적 표시 시간이며 입력 처리 완료나 첫 프레임 렌더링을 보증하지 않는다.
3. Instruments에서 **CodeRimMobile 한 프로세스**의 CPU 사용 시간과 물리 메모리 점유량(physical footprint)을 읽을 수 있는 템플릿을 준비한다. 모든 프로세스, 네트워크 페이로드, 시스템 로그를 수집하는 설정은 사용하지 않는다. 두 빌드에 같은 템플릿을 쓴다. 테스트 기기의 식별자는 로컬에서만 `UDID` 변수로 지정한다. `TEMPLATE`는 준비한 템플릿 경로다. 아래 명령은 이미 실행 중인 앱에 30초간 연결한다. 권한이 없거나 대상 프로세스와 두 지표를 분리할 수 없으면 중단하고 차단 사유를 남긴다.

```sh
SIDE=published
N=01
TRACE="$WORK/$SIDE/runs/$N.trace"
test ! -e "$TRACE" && /usr/bin/xctrace record \
  --template "${TEMPLATE:?}" --device "${UDID:?}" --attach CodeRimMobile \
  --time-limit 30s --output "$TRACE"
```

4. 30초 동안 사전에 기록한 동일 조작을 수행한다. Instruments에서 해당 프로세스의 구간 CPU 시간 합계(초)와 최대 물리 메모리 점유량(MiB)을 읽어 기록한다. CPU 사용률, 샘플 수, 누적 할당량은 대체값으로 쓰지 않는다. 추적 파일 하나에는 단일 실행만 보관한다. 반복 번호는 `01`, `02` 순으로 늘리고 후보 측정에는 `SIDE=candidate`를 쓴다. 기존 파일은 덮어쓰지 않는다.
5. 성능 측정과 분리하여 같은 순서로 아래 화면을 캡처한다. 기기에서 원본 PNG를 그대로 `$WORK/$SIDE/screens/`로 복사한다. 이름만 바꾸고 픽셀, 상태 표시줄, 크기, 색, 알파는 손대지 않는다. 추가 화면은 양쪽에 같은 이름으로 모두 남긴다. 영문 소문자·숫자·하이픈으로 된 파일명과 `.png`만 지원한다. 이미지별로 8비트 RGB 또는 RGBA 한 장이 필요하다.

| 파일 | 관찰할 내용 |
| --- | --- |
| `dashboard.png` | 합성 사용량과 현재 선택된 기기가 표시됨 |
| `settings.png` | 설정으로 이동하여 두 테스트 기기 확인 |
| `providers.png` | 공급자 목록의 순서와 선택 상태 확인 |
| `search.png` | 동일 검색어의 결과 확인 |
| `device-menu.png` | 같은 테스트 기기의 옵션을 열어 연결 해제 항목 확인 |
| `disconnect-confirmation.png` | 연결 해제 확인창이 선택한 기기와 일치함 |
| `disconnect-cancelled.png` | 취소 후 두 기기가 모두 유지되고 조작 가능함 |
| `island-compact.png` | 테스트용 Live Activity의 축소 상태 확인 |
| `island-expanded.png` | 길게 눌러 확장한 뒤 공급자와 수치 확인 |
| `lock-screen.png` | 잠금 화면에서 같은 Live Activity의 기기, 공급자와 수치를 조작 전에 확인 |

6. 잠금 화면에서 공급자 전환과 기기 선택을 순서대로 수행하고 화면 갱신 및 복귀를 `lock-screen-navigation`에 기록한다. 두 빌드의 전환을 같은 조건으로 촬영하고 애니메이션과 중간 상태도 검토한다. VoiceOver로 초점 순서, 공급자 이름·값과 기기 선택 버튼을 확인해 `lock-screen-accessibility`에 기록한다. 동영상과 접근성 관찰 원본은 측정 폴더에 비공개로 보관한다. 알림이나 실사용 정보가 섞일 수 있으면 해당 시험을 보류한다.
7. Dynamic Island가 없는 기기에서는 `supportsDynamicIsland`를 `false`로 적고 두 Island 동작은 `null`로 남긴다. 해당 이미지를 대체하지 않는다. 이 비교에서도 잠금 화면과 나머지 항목은 검사된다. Island 항목은 `BLOCKED`로 남기고 지원 기기에서 두 빌드의 비교 세트를 별도로 만든다. 기기별 결과를 합쳐 한 번의 성공으로 보고하지 않는다.

## 입력 형식

각 디렉터리의 `capture.json`은 다음 형식이다. 아래 예시는 의도적으로 실행할 수 없는 빈 양식이다. 실제 테스트 기기에서 수집한 경우에만 `source`를 `physical-iphone`, `dedicatedFixture`를 `true`로 기록한다. 동작 확인에는 성공 시 `true`, 실패 시 `false`를 적는다. 빠진 항목에는 값을 추정해 채우지 않는다. 각 추적 번호에 대응하는 `samples` 항목을 순서대로 하나씩 추가한다. 두 빌드 모두 실제 설치에 사용한 동일 서명본 안에서 앱과 확장 실행 파일의 SHA-256을 각각 구한다. `APP`은 해당 `CodeRimMobile.app` 경로다. `sourceCommit`에는 서명본 빌드 기록에서 확인한 소스의 전체 커밋 ID를 적는다. 기준은 `14c332b30fd35cd266b40a4f9384b4b065b63707`이고 후보는 검증할 커밋이다. 실제 먼저 설치한 쪽은 `installOrder`에 `1`, 나중은 `2`로 기록한다. 설치 순서와 기준·후보 역할은 별개다. 기기가 Dynamic Island를 지원하면 `supportsDynamicIsland`를 `true`로 적는다. 수집 전에 공개판 v2.1.41과 후보 커밋, 설치 순서, 실제 설치한 빌드 번호와 해시를 별도로 대조한다. 도구는 입력한 해시만으로 실제 기기에 설치된 버전이나 공개판·후보 순서를 증명할 수 없다.

```sh
shasum -a 256 "$WORK/protocol.txt" "${APP:?}/CodeRimMobile" \
  "$APP/PlugIns/CodeRimLiveActivity.appex/CodeRimLiveActivity"
```

```json
{
  "source": null,
  "dedicatedFixture": null,
  "bundleID": "dev.coderim.mobile",
  "executableSHA256": null,
  "extensionSHA256": null,
  "sourceCommit": null,
  "installOrder": null,
  "supportsDynamicIsland": null,
  "protocolSHA256": null,
  "observed": {
    "dashboard": null, "settings": null, "providers": null,
    "search": null, "device-menu": null, "disconnect-confirmation": null,
    "disconnect-cancelled": null, "island-compact": null, "island-expanded": null,
    "lock-screen": null, "lock-screen-navigation": null, "lock-screen-accessibility": null
  },
  "samples": [
    {"tapFrame": null, "readyFrame": null, "fps": null, "cpuSeconds": null, "peakFootprintMiB": null}
  ]
}
```

이전 9개 동작 양식은 기존 실패와 이미지 차이를 유지한다. 새 관찰값과 빌드 지문이 없는 항목은 `BLOCKED`로 남는다. 두 빌드의 확장이 같을 수 있다. `declaredLiveActivityBuilds`는 선언값이므로 설치한 앱과 그 안의 확장, 서명·소스 연결을 원본과 대조해야 한다.

측정할 수 없었던 항목은 양식의 키와 반복 순서를 유지하고 `null`로 남긴다. 예를 들어 앱이 이미 열려 있으면 세 영상 항목을 비워 두고 해당 회차의 30초 추적과 CPU·메모리 값을 기록한다. 한쪽 한 회차라도 빠진 지표에는 중앙값을 내지 않는다. 정해진 양쪽 추적 파일 개수와 대상 일치 조건은 유지한다.

두 빌드의 모든 회차는 같은 고정 촬영 속도를 사용한다. `fps`에는 실제 초당 프레임 수를 1~1000 사이의 정수로 적는다. 소수인 값을 반올림하지 않는다. 조건에 맞게 측정할 수 없으면 해당 회차의 영상 항목을 `null`로 두고 사유를 기록한다. 기록된 촬영 속도가 둘 이상이면 `mixedFrameRates`에 해당 값이 표시되고 `Launch timing`은 `BLOCKED`가 된다. 실행별 측정값과 다른 실패 기록은 유지하되 `launchMs` 중앙값과 차이는 계산하지 않는다. CPU와 메모리는 각 지표의 누락 여부에 따라 독립적으로 비교한다.

## 오프라인 비교와 판독

```sh
python3 -IB Scripts/rust_migration/release_checks/run.py --platform iphone \
  --reference "$WORK/published" --candidate "$WORK/candidate" \
  --output "$WORK/results-iphone"
python3 -IB Scripts/rust_migration/release_checks/run.py --verify "$WORK/results-iphone"
```

선택 인자 `--device "$UDID"`를 더하면 추적의 기기 ID와 일치해야 한다. 도구는 `xctrace export --toc`로 로컬 원본의 대상 프로세스, 실제 iPhone 형식의 ID, 모델, OS 일치 여부를 검사한다. 지원하지 않는 TOC 구조, 중복 기록, 누락된 자료 또는 도구는 `BLOCKED`로 남는다. 화면 크기나 픽셀 차이, 보고된 동작 실패는 `FAIL`로 남는다. 화면 한 쌍이 누락되거나 손상되면 해당 항목을 차단하고 다른 쌍의 차이는 그대로 보고한다. 실행 파일 해시가 비어 있으면 명시된 동작 실패는 출처 미확인으로 남기고 빌드 비교를 중단한다. 시간·배터리 등 시스템 영역 차이도 포함하므로 실패 원인을 원본에서 확인한다.

`iphone-comparison.json`에서 원본별 해시, 픽셀 차이와 좌표 범위, 실행별 측정값 및 중앙값을 확인한다. 차이는 후보에서 공개판을 뺀 값이다. `traceSHA256`은 추적 디렉터리 안의 파일을 정렬하여 각 상대 경로의 UTF-8 바이트와 NUL, 파일 내용의 SHA-256 바이트를 순서대로 모아 구한 SHA-256이다. `tocSHA256`은 목차만 식별한다. 두 해시는 전자서명이 아니다. 목차만으로는 실제 30초 구간이나 CPU·물리 메모리 표의 내용을 확인할 수 없다. Instruments에서 해당 구간, 대상 프로세스와 두 지표를 원본과 대조한다. CPU·메모리 수치는 사람이 읽은 값이며 시작 시간은 프레임 차를 촬영 속도로 나누어 밀리초로 환산한다. 측정치, 실행 파일 연결, 원본 화면의 출처와 전환·접근성·전력 측정은 별도 확인이 필요하다. 모든 화면이 같아도 최종 판정은 `UNVERIFIED`다. `--verify`는 출력 파일의 일관성만 검사하며 이 상태를 바꾸지 않는다.
