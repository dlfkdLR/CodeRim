# 모션 측정 자료와 판독법

[대조 보고서로 돌아가기](../motion.md)

## 기준과 격리

- Swift 2.1.41은 `6ae4bb7132a7d5af9088530f8f62c4edcefa0f2b`의 [CodeRim 소스](../../../../Sources/CodeRim/)를 기준으로 삼았다. 해당 디렉터리의 작업 트리 차이는 0건이다. 렌더링에는 기존 Xcode Debug의 `@testable import CodeRim` 모듈과 리소스 번들을 링크했다. 배포용 Swift 바이너리를 새로 빌드하거나 실행하지 않았다.
- Rust Preview `2.1.41-rust.1` 빌드 `20141.1`은 `.build/rust-rewrite/mac-preview-xvhtddje`의 유니버설 앱과 `macos-build.json`을 확인했다. 메타데이터의 입력 252개가 현재 파일의 SHA-256과 모두 일치했다. 입력 다이제스트는 `aaddb4cf69c5d9bc39e38c366ced89a92f9b01cee6d0e254662bef63199dd58c`, 앱 실행 파일은 `2b8e491799544c30f82db102643bba7da2ce8ec70f229e9e9c2faa4c37f810c0`이다.
- [macOS](../../../../rust/platform/macos/), [presentation](../../../../rust/crates/presentation/), contracts를 임시 폴더에 복사하고 측정용 진입점만 붙였다. 렌더링과 입력 계산 본문은 그대로 두고 번들의 ProviderLogos를 읽었다. Apple Silicon에서 오프라인 디버그 빌드를 사용했다. [기존 검수의 시간 주입 경로](../../../../rust/platform/macos/src/native/smoke/notch/matrix.rs#L178)와 같은 오른쪽·중형·제공업체 1개 조건의 4개 시점에서 독립 렌더 PNG와 패키지 검수 PNG가 바이트까지 일치했다. [파일별 SHA-256](package.csv)
- 일반 앱 실행, 화면에 창 표시, 실제 계정 사용, 전역 포인터 이동, 시스템 설정 변경, 알림 발송 및 소리 재생은 하지 않았다. 별도 HOME·환경설정·임시 디렉터리에서 합성 데이터로 실행하고 네트워크와 사용자별 앱 데이터 경로 접근을 제한했다. 모든 패널 캡처에서 `isVisible == false`를 확인했다. 표시 링크의 실시간 전달과 WindowServer 합성 비용은 측정 범위 밖이다.

## 다시 측정하는 순서

1. 합성 화면과 사용 영역을 1512×982pt로 같게 두고 2배율로 그린다. 오른쪽 중형, 기본 색상, 영문, 다크 콘텐츠, 포인터로 펼침, 양쪽 모두 동작 줄이기가 꺼진 조건이다. Codex 60%, Claude 20%, Cursor 80% 순서로 준비한다. 한도 두 개, 주간 20%, 오늘 1,200토큰, Test plan을 썼다. 카드의 문구는 각 구현의 표시 경로에 맞춰 주입했다. Rust의 `DesktopState::sample()`에 들어 있던 임의 강조색과 리셋 시각은 각각 [엔진의 기본 강조색](../../../../rust/apps/desktop/src/engine/view.rs#L517)과 Swift에 맞춘 빈 값으로 바꿨다.
2. Swift는 [NotchViewModel](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchViewModel.swift#L61)을 [NotchRootView](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L7)에 전달해 숨긴 NSWindow의 NSHostingView에 둔다. 16ms 간격으로 6번 레이아웃을 준비한다. 펼침·접기는 `withAnimation(NotchMotion.unfold)`, 첫 카드와 이동은 `spring(0.18, 0.85)`, 닫기는 `easeOut(0.18)`에서 모델을 바꾼다. 실제 컨트롤러에 있는 해당 변경 블록과 뷰에 붙은 애니메이션이 함께 적용된다. 타이머·포인터 이벤트는 직접 보내지 않는다.
3. 모델 변경 직전부터 `CACurrentMediaTime`으로 시간을 재고 레이아웃 직전, `cacheDisplay` 직전과 직후를 기록한다. Rust는 같은 신호 순서, 같은 신호 간격으로 [Drawing.update](../../../../rust/platform/macos/src/native/notch/scene.rs#L214)를 호출하고, Swift 캡처 **시작** 시각을 [present_frame](../../../../rust/platform/macos/src/native/notch.rs#L644)에 주입한다. 그 뒤 숨긴 NSPanel 안의 실제 Surface를 같은 방식으로 캐시한다. 두 앱의 동시 화면 녹화와는 다르다. Swift 픽셀이 어느 디스플레이 갱신 시점의 상태인지는 이 측정만으로 특정할 수 없다.
4. 노치 중심축을 0.5pt 격자에 정렬하고 각 변의 화면 끝에서 안쪽으로 센다. 외곽 깊이는 중심선에서 알파 128/255 이상인 본체의 연속 길이로 측정한다. 반올림으로 첫 픽셀이 비는 경우 최대 1.5pt 이내 첫 유효 픽셀부터 센다. 면적과 겹침 비율은 축 좌우 각 225pt, 깊이 174pt 범위의 같은 기준으로 계산했다. 카드가 섞인 프레임의 면적 비교는 제외했다.
5. 오른쪽 카드의 중심과 높이는 가장자리에서 185pt 안쪽의 세로선에서 읽었다. 알파 6/255 이상인 픽셀들의 중앙값을 배경 불투명도 추정치로 쓴다. 그 절반 이상인 첫·끝 좌표로 높이와 중심을 구했다. 6/255 미만은 0으로 기록하므로 잔상이 완전히 사라졌다는 의미는 아니다. 같은 축에서 아래 방향이 양수다.
6. 클릭 실험은 [Surface의 투명 버튼](../../../../rust/platform/macos/src/native/notch/targets.rs#L142)을 설치·재배치하고 `hitTest`가 돌려주는 접근성 식별자를 읽는다. Swift는 [cellIndex](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L790)와 [ringCenter](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchLayout.swift#L172)로 기대 대상을 계산한다. 실시간 이벤트 송신, 창의 마우스 통과 여부, 클릭 시의 최종 명령 실행은 별도 검증 대상이다.

## 원자료로 검산하기

저장소 루트에서 다음 명령을 실행하면 [검산 스크립트](verify.py)가 Python 표준 라이브러리만으로 표본 수, 비가시 조건, 두 플랫폼의 시간 대응, 패키지 해시 열, PNG 무결성과 문서 링크를 검사한다. 카드 곡선 오차, 본체 마스크와 깊이, 히트 테스트, 회전·사용량 각도 차이, 프레임 지속 조건도 저장된 표에서 다시 계산한다. 프로그램을 실행하거나 원본 프레임을 다시 그리지는 않는다.

```sh
python3 Documentation/RustRewrite/macOS-recheck/motion/verify.py
```

## 데이터 묶음

| 파일 | 건수 | 읽는 방법 |
| --- | ---: | --- |
| [독립 캡처](samples.csv) | 90쌍 | 시점마다 새 창을 준비했다. A는 각 시각을 세 번 따로 측정했다. 주된 시간 비교에 사용했다. |
| [변·크기·카메라](edges.csv) | 75쌍 | 한 링, 네 변 × 세 크기 + 카메라 상단 세 크기. 접힘, 펼침 목표 80·160·336·700ms를 각 조합당 한 창에서 측정했다. |
| [대조 및 준비 프레임](control.csv) | 247쌍 | 연속 캡처 133쌍과 독립 측정을 준비한 114쌍. 측정 간섭을 확인하는 용도다. |
| [히트 테스트](hits.csv) | 1,092점 | 4변 × 3크기 × (10시각 × 최종 중심 3곳 + 700ms의 첫 경계 주변 61점). `none`은 링 버튼을 만나지 못한 경우다. |
| [그리기 지속 조건](live.csv) | 165행 | Rust 15상태 × 11시각. `display_frames`는 표시 링크를 계속 요청할 논리 조건이다. 실제 콜백 횟수는 세지 않았다. |
| [스프링 응답](springs.csv) | 9종 | SwiftUI Spring과 Rust Motion을 각각 0~2,000ms, 1ms 간격으로 0→1 단독 입력에 비교했다. 총 18,009쌍이다. |
| [그라데이션](gradient.csv) | 28쌍 | 4가지 팔레트 × 0~3초, 0.5초 간격. 양수는 시계 방향이다. |
| [로고·글자·버튼의 밝은 영역](ink.csv) | 34쌍 | 펼침 완료 3회 × 로고와 레이블 6곳, 포인터 진입 8시점 × 아이콘 2곳이다. |
| [사용량 호의 길이와 색](sweep.csv) | 16쌍 | H·I의 각 8시점에서 채도가 있는 띠를 읽었다. |
| [새로고침 회전각과 반지름](turn.csv) | 8쌍 | J의 새로고침 전후에서 그려진 호의 회전량과 크기를 비교했다. |
| [패키지 대조](package.csv) | 4쌍 | 패키지 검수 폴더의 기존 PNG와 격리 Rust 렌더러의 동일 시점 PNG를 대조했다. |

### 시나리오 이름

| 기호 | 신호와 그림 |
| --- | --- |
| A | [왼쪽부터 6시점의 펼침](open.png). 그림은 반복 1회차다. |
| B | [펼친 뒤 700ms에 접기](close.png) |
| C | [처음 첫째 링에 카드 표시](insert.png) |
| D | [첫째 카드가 표시된 뒤 셋째로 이동](glide.png) |
| E | [접는 중 다시 펼치기](reverse.png). 실제 방향 전환은 접힘 시작 후 122.4~130.1ms였다. |
| F | [첫째 카드 닫기](dismiss.png) |
| G | [설정·계정 버튼에 포인터 진입](controls.png) |
| H·I | [60→90%](reading.png)와 [60→0%](clear.png) |
| J | [두 뷰에 새로고침 상태 직접 주입](spin.png). Swift 앱에서 이 상태에 도달하는 연결은 확인되지 않았다. |

### 열과 오차

- 시간 열은 모두 ms다. `requested_ms`는 희망 시각이고, 그림의 열 제목은 실제 `swift_capture_ms`다. `rust_sample_ms`는 그 시각을 복사한 가상 시각이다. `trigger_interval_ms`는 직전 신호부터 현재 신호까지다. 실제 창이 정지했거나 프레임을 건너뛰었는지는 이 숫자로 판정할 수 없다.
- `depth`, `handle_length`, `handle_depth`, `card_along`, `card_length`는 pt다. `area`는 pt², `mask_iou`는 알파 마스크 교집합 면적을 합집합으로 나눈 값이다. RGB, 글리프, 입력, 카메라에 가리는 부분은 이 값에 반영되지 않는다. `lit`은 마스크 안에서 픽셀별 최대 RGB 채널을 255와 배율 제곱으로 나눈 합이다. 시각적 일치율이 아니다.
- `rust_target_live`는 셀 순서대로 판정 사각형이 존재하는지 나타낸다. `rust_final_center_hit`의 각 문자는 최종 링 중심에 당시 걸린 버튼 번호다. 예를 들어 `-12`는 첫 지점에 링이 없고, 둘째에 첫 링, 셋째에 둘째 링이 있었음을 뜻한다. `rust_value`, `rust_spin_deg`, `rust_press`는 첫 셀의 내부 보간값이다.
- 연속 캡처에서 `trio/open`의 약 68~155ms 구간은 Swift 깊이가 27pt로 반복됐다. 별도 창에서 관찰한 130.1ms는 50pt다. 첫 결과를 실제 앱의 정지나 저프레임 증거로 쓰지 않았다. Swift가 매 프레임을 표시한다는 증거도 없다.
- 그라데이션은 [Swift의 각도 계산](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRingStyle.swift#L62)을 고정 시간에 호출하고 [ProviderRingProgressArc](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L108)에 회전각을 주입한 뒤 실제 `−90°` 회전을 적용했다. Rust는 실제 그라데이션 모드의 [draw_cell](../../../../rust/platform/macos/src/native/notch/scene.rs#L455)을 사용했다. [비교 그림](gradient.png)의 Swift 행에는 진행 호만, Rust 행에는 로고와 트랙까지 포함된다. 비교는 반지름 38.15픽셀의 색 띠만 썼다. 12시부터 1° 간격으로 360개의 sRGB 값을 읽고 각 구현의 0초 샘플과 회전시킨 현재 샘플 사이의 제곱오차가 최소인 각도를 구했다. 표본 순서를 뒤집었을 때의 오차도 비교했다. `rmse`는 0~255 RGB 채널의 제곱평균제곱근 오차다.


### 아이콘과 진행 호의 세부 측정

- [흰 획](ink.csv)은 투명 배경의 2배율 sRGB 이미지에서 RGB 세 채널 중 최솟값이 128/255 이상인 픽셀로 정의했다. 로고는 최종 링 중심의 반지름 13.5pt 안쪽, 레이블은 중심 아래 25~56pt에서 읽었다. 톱니와 계정 아이콘은 기준축 아래 180~218pt와 218~270pt, 가장자리에서 21~56pt 안쪽을 사용했다. 폭·높이는 해당 픽셀의 외접 사각형이며 임계값 미만이면 빈칸으로 둔다. bright_area는 그 픽셀 면적, ink는 임계값 없이 최솟값을 255로 나눠 합산한 면적이다. 흐리게 나타나는 도중의 폭은 불투명도 영향도 받는다. 측정 해상도는 0.5pt다.
- [회전](turn.csv)은 매번 갱신 전 60% 호를 별도로 기준 삼았다. 대략적인 링 중심에서 14~24pt 거리의 노란 부분에 대해 min(R,G)−B의 양수 부분으로 가중하고, 픽셀 중심에 원 방정식을 최소제곱으로 맞췄다. 이 원의 중심에서 색의 무게중심을 향하는 각도의 변화량이 회전각이다. 각 표본에서 직전 각도에 가장 가까운 방향으로 한 바퀴 경계를 처리했다. 표본 간 회전이 180° 미만인 조건에서 유효하다. 반지름 비율은 갱신 직전과 비교했다. rust_model 열들은 같은 시점의 내부 값이다.
- [사용량 호](sweep.csv)는 각 신호 직전의 원을 위와 같이 맞추고 그 원 위를 0.1°마다 읽었다. 가장 큰 채널과 가장 작은 채널의 차이가 해당 프레임 최댓값의 절반 이상이고 8/255 이상이면 색이 있는 것으로 봤다. 60% 기준 호에서 실제 216°를 넘은 만큼을 양 끝 둥근 부분의 보정값으로 뺐다. 음수는 0으로 제한했다. 40·60% 임계 결과도 수록했다. 표본 간격이 0.1°라도 실제 각도 정밀도는 반지름 약 38픽셀의 격자와 안티앨리어싱의 영향을 받는다. RGB는 채널 차이가 각 프레임 최댓값의 95% 이상인 구간에서 구한 채널별 중앙값이다. 호가 사라지면 빈칸이다.
