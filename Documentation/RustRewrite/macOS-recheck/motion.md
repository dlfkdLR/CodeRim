# macOS 모션 재검증 · Swift 2.1.41과 Rust Preview

[비교 목차](README.md) · [측정 방법·원자료](motion/README.md) · [독립 캡처 90쌍](motion/samples.csv) · [입력 좌표 1,092점](motion/hits.csv)

**두 앱에서 본체를 펼치고 접는 움직임은 비슷하다. 카드가 나타나는 속도, 숫자가 바뀌는 방식, 색상 회전 방향과 클릭 대상은 다르다.** 먼저 확인할 부분은 포인터가 멈춘 상태에서 선택되는 제공업체다. 펼치는 중에는 한 좌표를 여러 링이 지나가며, 펼친 뒤에도 왼쪽·오른쪽 배치의 링 사이 경계는 중형 기준 9.91pt 차이가 난다.

비교 대상은 Swift `6ae4bb71`과 `rust-rewrite`의 현재 미커밋 코드, `mac-preview-xvhtddje`의 Rust 2.1.41-rust.1이다. 빌드 입력 252개의 해시를 확인했고 독자적으로 그린 Rust 기준 프레임 4장은 [패키지 검수 PNG](motion/package.csv)와 바이트까지 같았다. 합성 데이터와 비가시 렌더러로 진행했다. 일반 앱을 켜거나 사용자 창·계정·설정을 변경하지 않았다.

| 우선순위 | 관찰된 차이 | 사용자에게 미치는 영향 | 근거 수준 |
| --- | --- | --- | --- |
| P1 | 펼침 중 선택 대상 이동, 세로 경계 불일치, 정지 포인터 재판정 간격 | 기대한 카드가 늦게 뜨거나 인접한 서비스가 선택될 수 있다. | AppKit 히트 테스트 + Swift 판정식. 실제 클릭 결과는 미검증 |
| P1 | 첫 카드와 닫기의 불투명도, 설정 버튼으로 이동한 뒤 카드 유지, 계정 메뉴 형식 | Swift보다 카드가 빨리 뜨고 빨리 사라진다. 계정 조작 시에는 카드가 남을 수 있다. | 프레임 측정 + 코드 |
| P1 | 새 사용량을 중간 숫자로 연속 표시 | 실제로 받은 적이 없는 사용률이 잠시 읽힌다. 0으로 초기화할 때도 차이가 크다. | 프레임 측정 |
| P2 | 네 팔레트 모두 회전 방향과 색 순서가 반대 | 그라데이션을 켜면 3초 주기는 같아도 흐름이 다르다. | 색상 띠 측정 |
| P2 | 변 변경·크기 변경·페이지 이동·작업 행 강조·설정 전환 | 이전 선택이나 포인터 맥락이 유지되는 방식이 다르다. | 코드 중심 |
| 유지 후보 | 카메라 실측 크기 보존, 비공개 상태 전환 시 이전 내용 제거, 정지 조건 명시 | 가림·잔상·불필요한 그리기를 줄일 수 있다. | 일부 측정 + 코드. 실제 전력·시각 효과 미검증 |

이 문서의 P1은 사용자 조작이나 수치 해석에 먼저 영향을 주는 항목이고 P2는 이후 조정할 시각적 차이다. 아래 통과 기준은 후속 검증을 위한 제안이다.

## 1. 같은 시각의 실제 프레임

Swift는 기존 테스트 가능 모듈의 [NotchRootView](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L7)를 숨긴 NSHostingView에서 그렸다. Rust는 현재 소스의 [Surface](../../../rust/platform/macos/src/native/notch.rs#L111)와 [present_frame](../../../rust/platform/macos/src/native/notch.rs#L644)에 Swift의 실제 캐시 시작 시각을 주입했다. 조건은 2배율, 오른쪽 중형, Codex 60%·Claude 20%·Cursor 80%다. 그림의 열 제목은 신호를 준 뒤 캡처가 시작된 시각이다.

![오른쪽 중형 노치가 펼쳐지는 6시점. 위는 Swift, 아래는 Rust](motion/open.png)

| 동작 | 독립 표본 | 중심선 깊이 차이 평균 / 최대 | 알파 마스크 겹침 중앙값 | 판독 |
| --- | ---: | ---: | ---: | --- |
| 펼침 | 18쌍 | 0.25 / 1.0pt | 99.21% | 약 341ms에 71pt까지 넘어갔다가 약 701ms에 70pt로 돌아온다. |
| [접기](motion/close.png) | 8쌍 | 0.19 / 0.5pt | 99.09% | 약 301ms에 양쪽 모두 9pt, 약 704ms에 10pt다. |
| [접다 다시 펼치기](motion/reverse.png) | 8쌍 | 0.94 / 2.0pt | 96.38% | 접힌 지 122~130ms에 되돌렸다. 반전 후 약 30ms에는 29/27pt, 약 225ms에는 모두 66.5pt였다. |

마스크는 알파 50% 이상인 픽셀의 교집합을 합집합으로 나눈 값이다. 회색 설정 호, 글자, 링의 색과 입력 영역은 이 수치로 평가할 수 없다. 표본 시점별로 새 창을 준비했다. 초기에 연속 캡처하자 Swift에서 68~155ms 사이 27pt가 반복됐지만, 독립 캡처의 130.1ms에서는 50pt였다. [연속 캡처](motion/control.csv)를 실앱의 프레임 정지로 판정하지 않았다.

### 수식과 화면 사이의 차이

[Swift 모션 정의](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchMotion.swift#L10)와 [Rust 보간기](../../../rust/crates/presentation/src/notch/motion.rs#L15)의 스프링 9종을 1ms 간격으로 2초간 대조했다. 0→1 단독 응답 18,009쌍에서 Rust가 움직이는 구간의 최대 절대차는 3.4×10⁻¹⁶ 미만이었다. 정지 임계값으로 끝점을 확정하는 구간까지 포함하면 최대 0.000499 미만이다. [스프링별 피크와 정지 시각](motion/springs.csv)

- 본체는 응답 0.42초·감쇠 0.78이다. 첫 피크는 336ms, 정규화 값 1.019924다. 420ms는 종료 시각이 아니다. Rust 단독 응답은 623ms에 정지 조건을 처음 만족했다. 화면 전체는 다른 요소가 끝날 때까지 갱신될 수 있다.
- 셀은 0.36·0.82, 순서당 45ms씩 최대 180ms 지연한다. [Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L162)는 전체 셀 묶음을 선두에 맞춘 채 외곽으로 자르고, [Rust](../../../rust/platform/macos/src/native/notch/scene.rs#L370)는 현재 길이에 따라 묶음의 기준점을 옮기고 같은 외곽 경로로 자른다. 셀이 움직일 거리는 중형 10.53pt다. 펼침 초기에 로고나 숫자의 일부만 보이는 것은 양쪽에 공통이다.
- [Rust의 Motion.set](../../../rust/crates/presentation/src/notch/motion.rs#L90)은 진행 중인 스프링의 위치와 속도를 다음 스프링에 전달하고 지연을 다시 넣지 않는다. Bézier 계열은 샘플 속도를 0으로 돌려준다. 본체는 오버슈트를 허용하지만 셀, 설정 호와 계정 버튼의 일부 계산은 `unit()`으로 0~1에 잘린다. Swift의 지연된 뷰 재진입과 같은 처리라고 단정할 수 없다.
- 설정 호의 첫 등장은 마지막 셀 뒤, 퇴장은 지연 없는 200ms 가속이다. [접기 121ms](motion/close.png)와 [재진입 30~130ms](motion/reverse.png)에서 Swift 호는 프레임 끝으로 밀리거나 사라지며 Rust 호는 원래 끝 부근에 남는다. Swift는 [배치 후 전체에 배율을 적용](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L84)하고 Rust는 [중심을 정한 뒤 반지름을 변경](../../../rust/platform/macos/src/native/notch/scene.rs#L552)한다. 본체 깊이를 맞춘 뒤에도 확인해야 할 차이다.

## 2. 포인터·클릭·페이지

### P1 · 이동 중인 링과 멈춘 포인터

[Swift의 cursorMoved](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L424)는 진입한 이벤트 안에서 펼침 상태를 먼저 바꾸고, 최종 노치 사각형과 링 중심 기준으로 카드를 정한다. [Rust의 inspect](../../../rust/platform/macos/src/native/notch/input.rs#L117)는 펼치기 전 장면에서 현재 위치를 판정한 다음 `hover`를 호출한다. 펼침 중에는 셀 노출률이 0.35를 넘고 셀 중심이 마스크 안에 있을 때만 [현재 셀의 버튼](../../../rust/platform/macos/src/native/notch/scene.rs#L380)을 둔다.

| Rust 입력 실험 | 링 버튼 없음 | 최종 중심의 제공업체와 다른 링 | 최종 중심과 같은 링 |
| --- | ---: | ---: | ---: |
| 80ms | 33 | 3 | 0 |
| 120ms | 12 | 24 | 0 |
| 160ms | 6 | 0 | 30 |
| 180ms·200ms·336ms·700ms 각각 | 0 | 0 | 36 |

한 시각에 네 변 × 세 크기 × 3개 최종 중심을 검사했다. 예를 들어 오른쪽 중형의 130.1ms에는 최종 Claude 위치에 Codex 버튼이, 최종 Cursor 위치에 Claude 버튼이 있었다. **그 시점에 그려진 링을 따라간 결과**다. 이 수치만으로 잘못된 서비스에 실제 요청이 전송됐다고 볼 수 없다. [독립 캡처 A-1-120](motion/samples.csv) · [전체 좌표 결과](motion/hits.csv)

정지 포인터에서는 차이가 더 커질 수 있다. [Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L381)는 이동 이벤트와 300ms 주기 검사를 병행한다. [Rust 프레임](../../../rust/platform/macos/src/native/notch.rs#L679)은 버튼 위치를 갱신해도 `inspect`를 다시 부르지 않는다. [브리지](../../../rust/platform/macos/src/native/mod.rs#L725)의 표시 화면 확인은 1초를 기준으로 하고 업데이트 대기 시간과 메인 큐 지연의 영향을 받는다. 다른 입력이 없으면 카드 선택이 늦거나 지나간 링에 잠시 남을 가능성이 있다.

**재현과 통과 기준** — 세 제공업체를 둔 뒤 접힌 손잡이 중앙에 진입하고 포인터를 멈춘다. 한 번은 100~140ms에 누르고, 한 번은 180ms 이후까지 기다린다. 펼침 중에는 현재 보이는 링과 누른 대상이 같아야 한다. 움직임이 끝나면 포인터를 다시 움직이지 않아도 한 화면 갱신 안에 최종 카드가 선택돼야 한다. 각 프레임에서 포인터와 후보가 달라질 때만 재판정하고, 누른 서비스의 ID와 범위를 손을 뗄 때까지 보존하는 방식을 권한다.

### P1 · 정지 후에도 남는 세로 경계 차이

[Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L790)는 링 중심 ±피치 절반을 쓴다. [Rust의 slot과 ring_along](../../../rust/platform/macos/src/layout.rs#L527)은 세로에서만 중심이 다르다. 중형의 피치는 102.52pt이고 링은 슬롯 중앙보다 9.91pt 위에 있다. 따라서 두 링 중심의 중간에서 **5pt 아래**를 가리키면 Swift 계산은 둘째, Rust 히트 테스트는 첫째다. 700ms에 경계 ±15pt를 0.5pt 단위로 확인했다.

| 배치 | 소형 | 중형 | 대형 |
| --- | ---: | ---: | ---: |
| 왼쪽·오른쪽 각각, 첫 경계 아래에서 서로 다른 범위 | 0.5~7.5pt | 0.5~9.5pt | 0.5~12.0pt |
| 위·아래 각각 | 경계선 한 점 | 경계선 한 점 | 경계선 한 점 |

경계선 한 점은 인접 영역의 끝점 포함과 버튼 순서의 영향도 받는다. 세로 구간의 차이는 그보다 넓다. 같은 링 중심에서 hover, 클릭, 접근성 버튼을 계산하고 양쪽 경계 ±0.5pt 테스트를 추가하는 것이 좋다. 레이블까지 한 셀로 묶는 정책을 유지할 경우 사용자가 보는 강조 표시와 클릭 대상도 일치시켜야 한다.

### 손잡이, 여백과 페이지 전환

- [Swift의 접힌 손잡이](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L298)는 일반 중형에서 78.97×21.81pt, [Rust](../../../rust/platform/macos/src/layout.rs#L518)는 103.04×33.85pt다. 깨우는 사각형 면적은 약 2.02배다. 진입은 쉬워지지만 근처 메뉴·창 가장자리를 지나갈 때도 더 자주 열린다. 펼친 뒤 Swift는 본체와 컨트롤의 합친 사각형, Rust는 [실제 외곽·카드·컨트롤·손잡이](../../../rust/platform/macos/src/native/notch/input.rs#L127)를 쓴다. 투명한 부분에서 클릭을 통과시키는 방식도 달라진다.
- [Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L445)는 셀이나 설정·계정 위에 있을 때 손가락 포인터를 켠다. [Rust](../../../rust/platform/macos/src/native/button.rs#L92)는 드래그 가능한 활성 버튼의 사각형에 손가락 커서를 등록한다. 설정 버튼을 눌렀을 때 한 번 더 원 안인지 검사한다. 모서리에서 커서만 바뀌고 클릭은 무시되는 경우가 있는지 살펴야 한다.
- 양쪽 모두 카드 이탈 250ms, 노치 이탈 450ms다. 재진입 시 Swift는 예약된 작업을 취소하고, Rust는 [현재 만료값과 일치하는 콜백만 실행](../../../rust/platform/macos/src/native/notch/input.rs#L60)한다. 고정·항상 표시·계정 조작·작업 완료 미리보기 동안에는 접기 조건이 달라진다. 일반 클릭만으로 고정되지는 않는다.
- [Swift 페이지 이동](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchViewModel.swift#L39)은 현재 카드를 해제한다. [Rust](../../../rust/platform/macos/src/native/notch/input.rs#L324)는 보던 슬롯 번호를 다음 페이지에 이어 가며 마지막 페이지가 짧으면 마지막 서비스로 옮긴다. 스크롤의 주축 선택, 0.1 초과 조건, 200ms 제한은 같다. Swift는 [본체 안에서만](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L800) 페이지를 넘긴다. Rust는 카드에서 세로 스크롤을 먼저 소비하고 그 밖의 수신 영역에서는 본체 여부를 다시 확인하지 않는다. 긴 카드의 휠은 [직접 오프셋을 더하고 범위를 제한](../../../rust/platform/macos/src/native/notch/card.rs#L579)한다. Swift ScrollView와 트랙패드의 관성·끝 반동이 같은지는 실기기 검증이 필요하다.
- [Swift의 크기·변·화면 변경](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchViewModel.swift#L106)은 첫 페이지로 돌아가고 선택을 비운다. [Rust](../../../rust/platform/macos/src/native/notch.rs#L364)는 같은 계정 범위에서 목록에 남은 첫 서비스와 선택을 유지하려 한다. 계정 범위·개인정보 설정·기존 항목 삭제 시 이전 화면과 교차 페이드 자료를 폐기한다. 민감한 이전 상태를 다음 카드로 넘기지 않는 동작은 유지할 가치가 있다.

## 3. 카드와 계정 조작

### P1 · 처음 뜨는 카드와 사라지는 카드

![첫 카드가 나타날 때 Swift와 Rust의 불투명도 비교](motion/insert.png)

이미 펼쳐진 상태에서 첫 링을 선택했다. 닫기는 카드가 완전히 뜬 뒤 선택을 해제한 **시점부터** 쟀다. 실제 포인터 이탈 시에는 보통 앞서 설명한 250ms 대기가 더해진다. 아래 수치는 카드 안쪽 한 세로선에서 구한 배경 알파의 추정치다. [시점별 데이터 C·F](motion/samples.csv) · [닫힐 때의 그림](motion/dismiss.png)

| 등장 후 | Swift | Rust | 해제 후 | Swift | Rust |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 43.6ms | 0.078 | 0.490 | 50.1ms | 0.867 | 0.584 |
| 90.1ms | 0.314 | 0.894 | 81.0ms | 0.718 | 0.373 |
| 130.1ms | 0.510 | 0.992 | 123.6ms | 0.502 | 0.141 |
| 170.1ms | 0.675 | 1.000 | 170.1ms | 0.314 | <0.024 |
| 230.1ms | 0.843 | 1.000 | 222.0ms | 0.165 | <0.024 |
| 310.1ms | 0.953 | 1.000 | 310.1ms | 0.043 | <0.024 |
| 453.2ms | 1.000 | 1.000 | 460.1ms | <0.024 | <0.024 |

[Swift 컨트롤러](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L450)는 진입에 0.18·0.85 스프링, 해제에 180ms 감속을 지정한다. 이 값만 보면 [Rust Tooltip](../../../rust/platform/macos/src/native/notch/card.rs#L483)과 일치한다. 하지만 [Swift 루트](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L56)는 선택 인덱스가 바뀌면 카드가 포함된 뷰에 0.5·0.86 이동 스프링도 적용한다. 등장 8점의 시각을 1ms로 반올림하고 단독 스프링 응답을 0~1에 제한해 비교했다.

- Swift 등장 알파의 평균 절대 오차는 0.5초 응답에서 **0.0130**, 0.18초 응답에서 **0.2513**이다. 해제도 1에서 0.5초 응답을 뺀 값과 오차가 0.0026이다. 바깥 애니메이션이 관여한다는 해석을 뒷받침한다. 이 측정으로 SwiftUI 내부의 우선순위까지 확정할 수는 없다.
- Rust 등장은 0.18초 응답과 오차가 0.00084다. 위치와 높이에만 긴 이동 스프링을 쓰고, 알파와 약 9.03pt의 출입 오프셋에는 짧은 곡선을 쓴다. 실제로 130ms에는 Swift가 반투명인 동안 Rust의 배경은 거의 불투명하다.

### 카드 이동과 내용 갱신

![첫 번째에서 세 번째로 바꿀 때 카드와 내용의 상대 위치](motion/glide.png)

[첫째에서 셋째로 이동한 D 표본](motion/samples.csv)에서 노치 기준점 아래를 양수로 두면 90.1ms의 카드 중심은 Swift −47.75pt, Rust −43.50pt다. 이것이 8점 중 최대 차이다. 224.3ms에는 58.75/59.75pt, 708.3ms에는 둘 다 92.75pt였다. 46~125ms의 Swift 행에서는 내용이 외곽과 어긋나 일부가 잘리고 Rust에서는 같은 상단 기준으로 내용이 겹친다. 정지한 카드 높이도 188.5/198.5pt로 다르다. 이 표본에서 Rust는 하단 새로고침 항목을 추가하고 제목과 계정 문구를 달리 표시했다. 높이 차이를 스프링 오차로 해석하면 안 된다.

[Swift 카드](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/TooltipCard.swift#L741)는 제공업체 식별자로 내용에 교차 페이드를 건다. [Rust 장면](../../../rust/platform/macos/src/native/notch/scene.rs#L227)은 같은 업체에서도 선택된 링 데이터나 카드 치수·언어·접근성 정보가 달라지면 [이전 내용을 보관하고 160ms 페이드](../../../rust/platform/macos/src/native/notch/card.rs#L525)를 다시 시작한다. [카드 링크](../../../rust/platform/macos/src/native/notch/card.rs#L571)는 표시와 교차 페이드 두 값이 각각 0.4 이상일 때만 활성화한다. 작업 시간 등 자주 변하는 필드로 전체 카드가 거듭 흐려질 가능성이 있다. 반복 갱신 중의 실제 밝기는 측정하지 않았다.

**권장 수정과 기준** — Swift의 실측 곡선을 기준으로 카드 출입을 조율한다. 표에서 처음 다섯 시점의 알파 차이가 각 0.08 이내이고, 이동 종료 시 카드 중심 차이가 1pt 이내인지 본다. 같은 서비스의 숫자와 시간은 바뀐 부분만 갱신한다. 빠르게 세 장을 오가도 이전 서비스의 링크가 눌리거나 계정 변경 전 내용이 비치지 않아야 한다.

### 설정 호에서 계정 버튼까지

![설정 호에 포인터가 올라간 뒤 톱니와 계정 버튼의 순차 등장](motion/controls.png)

- [Swift 호](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/SettingsOrb.swift#L69)와 [Rust 그리기](../../../rust/platform/macos/src/native/notch/scene.rs#L552)는 톱니를 −60°·절반 크기에서 시작해 0.36·0.70 스프링으로 드러낸다. [계정 버튼](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L70)은 80ms 지연 뒤 0.30·0.82, 연결부는 0.32·0.86이다. [Rust 설정값](../../../rust/platform/macos/src/native/notch/scene.rs#L280)도 같다. 그러나 [흰 획을 실측](motion/ink.csv)하면 차이가 난다. 128.3ms에 톱니의 폭은 Swift 15.5pt, Rust 13pt다. 710.2ms에는 톱니와 계정 아이콘이 각각 Swift 17.5pt, Rust 14pt였다. 이때 두 아이콘의 중심 차이는 축별 0.25pt 이내다. 스프링을 바꾸기 전에 [심볼 여백을 포함한 축소](../../../rust/platform/macos/src/native/notch/paint.rs#L194)를 조정하는 편이 좋다.
- 계정 버튼의 [Rust 입력 영역](../../../rust/platform/macos/src/native/notch/targets.rs#L20)은 계정 노출률이 0.45를 넘을 때 열린다. [바탕을 직접 누르는 경로](../../../rust/platform/macos/src/native/notch/input.rs#L184)는 같은 조건을 확인하지 않는다. 등장 직후 아직 투명한 위치를 눌렀을 때 실제 메뉴가 열릴지는 이벤트 전달을 포함한 확인이 필요하다. 두 경로에 같은 판정을 쓰면 이 차이를 없앨 수 있다.
- 링에서 설정 호로 이동하면 Swift는 카드 바깥에서 해제 대기를 시작한다. [Rust](../../../rust/platform/macos/src/native/notch/input.rs#L167)는 카드와 컨트롤에 머무는 동안 모두 해제 대기를 취소한다. [메뉴를 여는 코드](../../../rust/platform/macos/src/native/notch/menu.rs#L120)도 기존 카드 선택을 비우지 않는다. 계정 조작 전 카드를 닫을지, 유지할지 명시하고 동작 중 다른 서비스가 선택되지 않도록 해야 한다.
- [Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L110)는 기존 선택을 지우고 해당 변에 맞춰 일시적 NSPopover를 띄운다. 시스템 동작 줄이기에 따라 열기 애니메이션을 조절한다. [320pt 계정 팝오버](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchAccountPopover.swift#L55)는 네 줄을 넘으면 스크롤하고 Esc로 닫는다. [Rust](../../../rust/platform/macos/src/native/notch/menu.rs#L85)는 계정 버튼 중심에서 NSMenu를 열며 전체 새로고침과 노치 설정도 넣는다. 비공개 상태이거나 대상이 없으면 제공업체 설정으로 이동한다. 우클릭은 양쪽 모두 별도 맥락 메뉴가 있다. [Swift 우클릭](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L827)
- **재현 기준** — 카드를 연 채 호→계정→다른 링을 빠르게 왕복하고, 계정 메뉴를 Esc와 바깥 클릭 각각으로 닫는다. 계정 버튼이 나타나기 전에는 눌리지 않아야 하며 메뉴를 닫은 뒤에는 이전 카드가 남거나 포인터 밖에서 다시 펼쳐지지 않아야 한다. 메뉴 창 자체의 표시 시간은 실측하지 않았다.

## 4. 링, 로고, 숫자와 새로고침

### P1 · 호는 보간하고 숫자는 언제 바꿀 것인가

![60%에서 90%로 바뀔 때 숫자와 호 비교](motion/reading.png)

[Swift 진행 호](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L55)와 [Rust 셀](../../../rust/platform/macos/src/native/notch/scene.rs#L47)은 0이 아닌 값에 0.9·0.9 스프링을, 0으로 돌아갈 때 850ms 가감속을 쓴다. Swift는 줄어드는 끝까지 [마스크를 유지하고 마지막 둥근 점을 숨긴다](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L108). 표시 숫자는 달랐다.

| 바뀐 원자료 | 시각 | Swift에서 읽히는 숫자 | Rust에서 읽히는 숫자 |
| --- | ---: | ---: | ---: |
| 60→90% | 224.4ms | 90% | 75% |
| 60→90% | 435.1ms | 90% | 86% |
| [60→0%](motion/clear.png) | 428.3ms | 0% | 30% |
| 60→0% | 약 960ms | 0% | 0% |

[호의 색 띠를 따라 길이와 색을 측정](motion/sweep.csv)했다. 224.4ms에는 양쪽 호가 약 74.5%까지 차 있었고, 428.3ms의 초기화에서는 약 30%가 남아 있었다. 16쌍의 호 길이 차이는 최대 2.2°였다. 숫자의 차이가 곧 진행 호의 차이를 뜻하지 않는다. 반대로 색은 초기화 중에 달랐다. 428.3ms에 호 가운데 색의 sRGB 중앙값은 Swift (168, 255, 98), Rust (35, 255, 114)였다. 이때 Rust는 더 빨리 녹색에 가까워졌다. [Rust 색 채널](../../../rust/platform/macos/src/native/notch/scene.rs#L60)은 초기화에도 일반 사용량 스프링을 쓴다. Swift의 내부 색 공간과 보간 순서가 얼마나 기여했는지는 분리하지 못했다.

[Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L240)는 [최종 문자열](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchPercentageMode.swift#L17)에 숫자 글리프 전환을 붙인다. [Rust](../../../rust/platform/macos/src/native/notch/scene.rs#L536)는 호를 그릴 때의 보간값을 매번 반올림해 표시하고 999를 넘으면 999+로 바꾼다. 예를 들어 한도가 초기화됐을 때 Rust의 30%는 서버가 준 값으로 오해하기 쉽다. **숫자는 새 스냅샷으로 즉시 교체하고 글자 자체를 전환**하는 편이 좋다. 중간에 새 응답이 오면 호만 그 지점에서 이어 가고 화면 판독기·도움말과 최종 수치가 일치해야 한다.

기본 지름 44pt와 로고 크기 약 17.3pt는 [Swift 설계값](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchLayout.swift#L40)과 [Rust 셀](../../../rust/platform/macos/src/native/notch/scene.rs#L455)이 가깝다. [Swift 글리프](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderGlyph.swift#L187)와 [Rust 번들 로고](../../../rust/platform/macos/src/native/brand.rs#L18)의 [축소 그리기](../../../rust/platform/macos/src/native/notch/paint.rs#L230)는 외곽선과 굵기까지 같다고 볼 수 없다. Swift는 [서비스별 광학 배율](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderGlyph.swift#L109)을 두고, [퍼센트 글자](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchDesign.swift#L33)는 세미볼드다. Rust는 로고를 지정한 상자에 맞추고 숫자에 고정폭을 적용한다. [펼친 뒤의 세 차례 측정](motion/ink.csv)에서 밝은 로고의 폭은 Codex와 Claude 모두 양쪽 16.5pt, Cursor만 14/15pt였다. 세 퍼센트 문자열은 높이 10.5pt가 같고 폭 차이는 최대 0.5pt였다.

오래된 값의 불투명도 0.45와 소진 로고의 0.35, 투명도 줄이기에서 0.75와 0.7은 공통이다. 다만 Swift는 차단 상태를 소진으로 처리하고 Rust 셀은 사용률이 100 이상인지 본다. 차단 시 모델 입력도 함께 확인해야 한다.

### 새로고침은 한 번만 도는가

[직접 상태를 주입한 J 프레임](motion/spin.png)은 두 뷰의 표현 능력을 비교한다. **Swift 일반 앱에서 이 회전이 보인다는 증거로 쓰면 안 된다.** [그려진 진행 호로 계산한 회전각](motion/turn.csv)은 230.1ms에 124.42°/126.32°, 426.3ms에는 274.39°/275.23°였다. 960.2ms에는 둘 다 한 바퀴를 끝내고 처음 반지름의 약 93%를 유지했다. 측정한 8점의 최대 각도 차이는 1.90°였다.

- [Swift 클릭 연결](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift#L113)과 [개별 갱신](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift#L398), [저장소](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchUsageStore.swift#L355)는 중복 요청을 조율하고 수동 요청 시 응답 뒤 380ms 더 갱신 상태를 유지한다. 하지만 [컨트롤러 구독](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift#L144)에서 저장소의 갱신 집합을 [뷰 모델](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchViewModel.swift#L85)로 전달하는 경로는 찾지 못했다. [루트](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L201)는 해당 집합을 읽는다. [링 자체](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L82)는 상태가 켜지면 0.93배로 눌리고 950ms 동안 한 바퀴만 돈다.
- [Rust 모델](../../../rust/apps/desktop/src/engine/view/notch.rs#L52)은 갱신 상태를 넘긴다. [클릭](../../../rust/platform/macos/src/native/notch/input.rs#L240) 시 즉시 회전을 요청하고 같은 서비스의 반복 입력을 950ms 제한한다. [셀](../../../rust/platform/macos/src/native/notch/scene.rs#L67)은 상태가 새로 켜질 때도 회전을 요청하되 이미 돌고 있으면 다시 시작하지 않는다. [주입 결과](motion/live.csv)에서 475ms에 295.254°·0.9301배, 950ms에 360°·0.93배였다. 계속 갱신 중이어도 이 효과만으로 추가 프레임을 요구하지 않았다.
- 동작을 줄이거나 0%라 회전이 안 보일 때 Rust가 로고 대신 정지한 화살표를 쓰는 방식은 유지할 만하다. [접기를 시작하면](../../../rust/platform/macos/src/native/notch/scene.rs#L269) 셀 수치·회전·눌림 효과를 즉시 정리한다. 실험의 fold_read에서는 100ms의 64.83이 접기 신호를 준 140ms에 90으로 바뀌었다. 아직 남은 셀을 볼 수 있는 동안의 급변은 별도로 살필 부분이다.

### P2 · 그라데이션 방향과 색 순서

![네 가지 팔레트의 고정 시간 비교. Swift는 호만 분리해 그렸다](motion/gradient.png)

[Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRingStyle.swift#L62)는 날짜를 3초로 나눈 위상과 [최소 1/30초 간격의 TimelineView](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L108)를 쓴다. [Rust](../../../rust/crates/presentation/src/notch/motion.rs#L38)는 단조 시계를 30Hz, 90단계로 나눈 뒤 [새로고침 각도를 빼고](../../../rust/platform/macos/src/native/notch/scene.rs#L471) [Core Graphics 원뿔형 그라데이션](../../../rust/platform/macos/src/native/notch/paint.rs#L7)을 그린다. 서로 다른 시간 원점은 시작색 차이를 설명할 수 있다. 다음 결과는 각자 0초를 기준으로 비교했다.

[네 팔레트 28쌍의 색 띠 표본](motion/gradient.csv)에서 모두 0.5초에 Swift는 시계 방향 60°, Rust는 반시계 방향 60°였다. 1초에 +120°/−120°, 3초에는 둘 다 원위치다. 0초의 Spectrum을 아무리 회전해도 RGB 채널 오차는 최소 51.06이었다. 색 띠의 순서를 뒤집고 91° 돌리면 3.50까지 줄었다. **회전 방향과 팔레트 순서를 함께 확인해야 한다.** 좌표계 변환을 한 곳에서 처리하고, 0.5초마다 각도 차이 2° 이내, 3초 경계에서 색 불연속 없음, 새로고침 호는 기존 방향 유지를 기준으로 삼을 수 있다.

설정의 [Swift 미리보기](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRingStyle.swift#L98)도 실제 ProviderRing을 쓰지만 [Rust 미리보기](../../../rust/platform/macos/src/native/notch/paint.rs#L96)는 각도 0의 정지 그림에 가운데 수치를 넣는다. 실제 노치의 움직임을 미리 보고 선택할 수 있도록 같은 렌더링 경로를 쓰는 편이 좋다.
## 5. 네 변, 크기, 카메라, 위치 이동

[한 링으로 측정한 75쌍](motion/edges.csv)에서 일반 화면 12조건의 마스크 겹침은 접혔을 때 99.28~99.55%, 펼친 지 약 700ms에 98.62~99.56%였다. [Swift 외곽](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/SideNotchShape.swift#L78)과 [Rust 외곽 계산](../../../rust/platform/macos/src/layout.rs#L503)은 얕은 손잡이에서도 모서리를 먼저 확보한다. Swift의 원호와 [Rust의 3차 곡선](../../../rust/platform/macos/src/native/notch/paint.rs#L319), 픽셀 정렬에 작은 차이가 남는다. 아래 각 칸은 Swift/Rust 순서의 중심선 깊이이며 단위는 pt다.

| 상태 | 소형 | 중형 | 대형 |
| --- | ---: | ---: | ---: |
| 일반 네 변 접힘 | 8/8 | 10/10 | 12/12 |
| 왼쪽·오른쪽 펼침 | 56/56 | 70/70 | 87/87.5 |
| 위·아래 펼침 | 77/77.5 | 97/97 | 121/121.5 |
| 카메라 상단 접힘 | 25/32 | 32/32 | 40/32 |
| [카메라 상단 펼침](motion/camera-open.png) | 103/109.5 | 129/129 | 161/153.5 |

![가상 카메라가 있을 때 접힌 노치의 크기별 차이](motion/camera.png)

[Swift 모델](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchViewModel.swift#L407)은 200×32pt의 카메라 치수를 쓴 뒤 [노치 전체를 배율 조정](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L182)한다. 계산상 접힌 영역이 160×25.6, 200×32, 250×40pt가 된다. [Rust](../../../rust/platform/macos/src/layout.rs#L286)는 하드웨어 치수를 화면 단위로 보존하고 몸체와 셀에만 배율을 적용한다. **카메라 면적을 고정하는 Rust 방식을 유지하는 편이 좋다.** 합성 화면은 실제 카메라 구멍에 의해 가려지지 않는다. 실제 상단 메뉴바와의 간격, 카메라 옆 가용 영역 및 노치가 없는 외장 화면으로 이동할 때의 시간은 별도 검증 대상이다.

Rust에서 [접힌 호 옵션](../../../rust/apps/desktop/src/engine/view.rs#L771)을 켜면 카메라가 없고 서비스가 있을 때 접힌 길이도 서비스 수에 맞춘다. [각 서비스에 얇은 색 호를 남기고](../../../rust/platform/macos/src/native/notch/scene.rs#L442) 펼침 진행률에 반비례해 흐리게 한다. Swift의 기본 손잡이와 다른 추가 표현이다. 위 표와 입력 실험은 이 옵션을 끈 조건이다.

### 드래그와 변 전환

- [Swift의 Option 드래그](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchPanel.swift#L49)는 이벤트별 이동량을 누적한다. [Rust](../../../rust/platform/macos/src/native/notch/input.rs#L393)는 시작점 대비 화면 좌표 변화량을 가용 범위 안으로 제한한다. 드래그 동안 모델 갱신을 보류하되 개인정보 범위가 달라지면 이전 장면을 버린다. 끝까지 끌었다가 되돌릴 때 조작감은 포인터 이동량 계산의 영향도 받는다.
- [Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchViewModel.swift#L197)는 세로에서만 컨트롤 끝을 바꾼다. [Rust](../../../rust/platform/macos/src/layout.rs#L435)는 가로에서도 앞·뒤·자동을 적용한다. 자동일 때 진행 방향의 남은 공간과 컨트롤 길이+8pt를 비교한다. 두 쪽 모두 기존 끝과 새 끝에서 240ms 동안 각각 사라지고 나타나는 방식이다. [Swift 전환](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L125)과 [Rust 그리기](../../../rust/platform/macos/src/native/notch/scene.rs#L432)는 입장 24, 퇴장 16 설계 픽셀의 서로 다른 오프셋을 쓴다.
- 변 전체 변경은 [Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L584)와 [Rust](../../../rust/platform/macos/src/native/notch.rs#L427) 모두 이전 위치에서 160ms 페이드, 미완료 시 320ms에 대체 처리, 새 위치에서 접은 상태로 50ms 대기 순서다. Swift는 AppKit에 페이드를 맡기고 [Rust](../../../rust/platform/macos/src/native/notch.rs#L644)는 시간에 비례해 패널 알파를 직접 내린다. 중간 요청은 마지막 변경만 착지하도록 확인한다. 동작 줄이기에서는 변 변경을 즉시 적용한다.
- Swift는 직전 펼침 상태도 재개 조건에 넣는다. [Rust 착지](../../../rust/platform/macos/src/native/notch.rs#L542)는 장면·페이지·포인터 상태를 초기화하고 고정과 작업 완료 제안을 복구한다. 새 위치에서 포인터를 다시 확인한다. 포인터로만 펼쳐 둔 상태라면 Swift와 다른 결과가 가능하다. [Swift 화면 선택](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchGeometry.swift#L114)과 [Rust 화면 추적](../../../rust/platform/macos/src/native/notch.rs#L344)은 활성 화면 경로를 따라간다. 여러 모니터와 Dock 위치가 바뀌는 동작은 실측하지 않았다.

**재현 기준** — 세로 끝에서 컨트롤 위치를 자동 전환한 뒤 160ms 안에 오른쪽→위→왼쪽으로 바꾼다. 최종 왼쪽에 패널 하나만 남고 이전 위치에서 클릭을 가로채지 않아야 한다. 고정·항상 표시·포인터 진입·완료 알림을 각각 반복해 다시 열리는 기준을 확정한다. 0.8·1·1.25배에서 카메라 영역에 로고와 글자가 가리지 않는지도 확인한다.

## 6. 작업 표시, 완료 알림, 반복과 정지

### 작업 상태와 행 선택

| 항목 | Swift | Rust | 판독 |
| --- | --- | --- | --- |
| 안쪽 작업 호 | [90°를 1.1초마다 선형 회전](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L151). 뷰가 나타날 때 시작한다. | [90°·1.1초](../../../rust/crates/presentation/src/activity.rs#L33). 단조 시계와 12시 기준이다. | Swift 기본 호는 3시에서 시작한다. 반복 주기는 같아도 처음 보이는 위상은 다르다. |
| 입력 대기 | 0.9초 가감속을 왕복하며 1↔0.3으로 밝기가 변한다. | 1.8초 코사인 파형을 쓴다. | 양쪽 모두 투명도 줄이기에서 최저 0.65다. 중간 밝기와 시작 시점은 다르다. |
| 카드의 작업 행 | [작업 중 270°·1.4초, 대기 180°, 유휴 360°](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/TooltipCard.swift#L208) | [동일한 각도·주기](../../../rust/crates/presentation/src/notch.rs#L59). 현재 카드에서 보이는 회전 표시를 별도 추적한다. | 두 쪽 모두 미상은 빈칸이다. 새로고침 회전과는 독립된 표시다. |
| 행 강조 | [열 수 있는 행에 160ms 강조](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/TooltipCard.swift#L536) | [투명 입력 버튼](../../../rust/platform/macos/src/native/notch/targets.rs#L142)을 둔다. [설정용 강조 추적](../../../rust/platform/macos/src/native/button.rs#L197)은 노치에는 쓰지 않는다. | 어디를 눌러야 하는지 Swift 쪽이 선명하다. 키보드 포커스와 같은 행 강조를 권한다. |
| 행 펼치기 | [부모 그룹 단위로 개수를 제한](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/TooltipCard.swift#L598)하고 전체/축소로 전환한다. | [남은 공간에 따라 3~12행](../../../rust/platform/macos/src/native/notch/card.rs#L289)을 기본으로 두며 하위 작업도 따로 접는다. | 같은 세션 수라도 높이와 스크롤 이동이 다르다. 조작한 부모 행이 화면 안에 남아야 한다. |

Swift는 [활동 중 경과 시간 1초](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift#L250), [열린 패널의 세션 합계 5초](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift#L201), [초기화 문구 30초](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L818)로 갱신 경로를 나눈다. Rust는 [macOS 활동 탐색 2초, 파일 변경 시 다음 탐색을 200ms 이내로 앞당기는 경로](../../../rust/apps/desktop/src/engine/activity.rs#L322)가 있다. 이는 데이터 수집 주기다. 각 문구가 그때 반드시 다시 그려진다는 뜻은 아니다.

### 완료 시 펼침과 클릭

[Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift#L506)는 이벤트 묶음의 첫 항목으로 [5초간 펼치고 포커스 요청은 2초 더 허용](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L710)한다. 고정 또는 포인터가 안에 있으면 접기를 미룬다. [Rust](../../../rust/apps/desktop/src/engine/activity.rs#L389)는 하위 작업 소리 설정에 따라 대표 항목이 달라질 수 있다. 비공개 상태에서는 포커스 대상과 펼침을 만들지 않는다. [5초+2초](../../../rust/crates/presentation/src/notch.rs#L84)는 같고, [일련번호](../../../rust/platform/macos/src/native/notch.rs#L517)로 이전 알림의 지연 콜백이 새 알림을 닫지 않도록 한다.

[Swift](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchWindowController.swift#L545)는 세션 활성화가 성공하면 클릭 후 노치를 닫는다. 두 구현 모두 포커스 기회는 클릭 시 소모한다. [Rust](../../../rust/platform/macos/src/native/notch/input.rs#L176)는 활성화 결과를 알기 전에 임시 펼침과 카드 선택을 해제하고 명령을 보낸다. 대상 창이 사라졌거나 고정 중인 경우를 포함해 4.9·5.1·6.9·7.1초에 클릭해 볼 필요가 있다. [시스템 배너와 소리](../../../rust/platform/macos/src/native/notifications.rs#L280)는 독립 경로이며 발송·재생하지 않았다.

### 표시 링크와 동작 줄이기

[Rust 표시 링크](../../../rust/platform/macos/src/native/notch.rs#L582)는 패널이 표시되고 프레임이 필요한 경우에만 생성한다. 메인 런루프 공통 모드에서 동작하며, 그라데이션만 남으면 30Hz를 요청하고 다른 동작은 디스플레이 기본값을 쓴다. [프레임마다](../../../rust/platform/macos/src/native/notch.rs#L644) 전환 중인 띠, 활동 셀, 카드의 직전·현재 사각형 등을 다시 그리도록 요청한다. 조건이 끝나면 링크를 무효화한다. 이것만으로 실제 60·120fps나 전력 절감량은 알 수 없다.

[15상태 × 11시각 주입](motion/live.csv)에서 2초와 5초의 [프레임 요청 조건](../../../rust/platform/macos/src/native/notch/scene.rs#L330)은 다음과 같았다.

| 요청 유지 | 요청 종료 |
| --- | --- |
| 펼친 유효 그라데이션, 작업 중, 입력 대기, 카드 안의 작업 회전 | 기본 유휴, 0% 그라데이션, 단발 새로고침과 회전, 수치 변경과 0 복귀, 도중에 동작 줄이기, 줄이기가 켜진 작업 중, 접힌 작업·그라데이션·수치 변경 |

- [Rust 접근성 판정](../../../rust/platform/macos/src/native/notch/scene.rs#L15)은 앱 설정과 시스템 동작 줄이기 중 하나만 켜져도 적용한다. 100ms에 17.60° 회전·0.9437배였던 상태에 140ms부터 줄이기를 주입하자 즉시 0°·1배로 돌아가며 프레임 요청이 끝났다. 작업 중 표시 자체는 유지되고 움직임은 멈춘다. 이는 접근성 값을 넣어 검사한 결과다. 시스템 스위치를 직접 바꾸지는 않았다.
- [시스템 변경 알림](../../../rust/platform/macos/src/native/mod.rs#L338)은 [노치 재배치](../../../rust/platform/macos/src/native/mod.rs#L472)를 호출한다. [설정 애니메이션 정리](../../../rust/platform/macos/src/native/settings/motion.rs#L80)는 모델 갱신 시 스크롤·상태·새로고침 레이어를 다룬다. 시스템만 바뀐 순간 이미 움직이는 차트와 시트까지 멈춘다는 보장은 찾지 못했다.
- Swift는 [루트 전환](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchRootView.swift#L56)과 링 효과 다수에 시스템 값을 적용한다. 반면 [숫자 전환](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/ProviderRing.swift#L253), [카드 내용 전환](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/TooltipCard.swift#L742), 일부 명시적 애니메이션에는 같은 조건이 직접 붙어 있지 않다. 작업 호의 반복 시작 조건도 등장 시점에 검사한다. 시스템이 실제로 어느 효과까지 억제하는지는 별도 검증이 필요하다.
## 7. 설정·탭·차트·시트에서 실제 호출되는 경로

이 절은 소스 대조다. 운영체제의 시트·메뉴 표시 시간과 Swift Charts의 기본 애니메이션, Rust 설정 레이어의 화면 합성은 촬영하지 않았다.

### 메뉴와 설정 진입

Swift 상태 아이콘은 [NSMenu](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/App/StatusItemController.swift#L41)를 열며 사용량 화면은 [설정 안의 MenuPopoverView](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsView.swift#L18)를 쓴다. 이 구분이 중요하다. 공용 뷰 안의 [180ms 섹션 전환](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L467)과 [500ms 새로고침 아이콘 회전](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L645)은 설정 탭과 그 헤더에 그대로 적용되지 않는다. [설정 콘텐츠](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L126)에는 식별자 변경과 불투명도 전환이 있지만 [탭 버튼](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L214)은 선택값만 바꾸며 180ms를 지정하지 않는다. [설정 헤더의 새로고침](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuPopoverView.swift#L185)도 그 자리에서 아이콘을 돌리지 않는다.

Rust는 [모델 변경 후](../../../rust/platform/macos/src/native/mod.rs#L593) 필요한 경우 문서를 다시 그리고 [선택 항목으로 스크롤](../../../rust/platform/macos/src/native/settings.rs#L849)와 [설정 레이어 애니메이션](../../../rust/platform/macos/src/native/settings/motion.rs#L65)을 호출한다. 패널·제공업체·사용량 목적지가 바뀌면 스크롤 뷰 알파가 0.35→1로 180ms, 새 상태 문구는 0.5→1로 160~180ms 변한다. [전체 새로고침 명령](../../../rust/platform/macos/src/native/mod.rs#L524)과 [사용량 문서의 갱신 시작](../../../rust/platform/macos/src/native/settings/usage/dashboard/transition.rs#L125)은 각각 아이콘을 500ms 동안 돌리는 경로가 있다. 두 앱에 같은 시간이 적혀 있다는 이유로 설정의 전환이 같다고 판정할 수 없다.

### 숫자, 그래프와 키보드

| 비교 | Swift | Rust |
| --- | --- | --- |
| 개요와 상세 합계 | [개요](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsOverview.swift#L93)·[상세 합계](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/PeriodDetailView.swift#L26) 240ms, [세부값](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/PeriodDetailView.swift#L189) 200ms. 최종 텍스트의 숫자 전환이다. | [3차 감속식](../../../rust/crates/presentation/src/usage.rs#L268)으로 정수 자체를 240·200ms 보간한다. [메인 큐](../../../rust/platform/macos/src/native/settings/usage/dashboard/transition.rs#L17)에 약 1/60초 뒤 다음 표본을 예약한다. 120Hz 화면에서도 매 갱신에 맞춰 호출하는 방식과 다르다. |
| 중도 변경 | 화면의 제공업체 식별자가 바뀌면 뷰를 다시 만든다. | [문서 번호와 조건](../../../rust/platform/macos/src/native/settings/usage/dashboard/transition.rs#L162)을 확인한다. 이전 문서, 바쁜 상태, 다른 범위, 축약 형식 변경, 일부 자릿수 감소에는 보간을 생략한다. 오래된 표본 차단은 유지할 만하다. |
| 기간·계열·점 | [사용량 분석](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/UsageSettingsAnalytics.swift#L184)과 [상세 차트](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/AnalyticsViews.swift#L270)는 Swift Charts의 X축 선택 바인딩을 쓴다. 별도의 점 좌표 보간 시간은 확인되지 않는다. | [데이터 범위·단위·스타일·계열 비교](../../../rust/platform/macos/src/native/settings/usage/dashboard/transition.rs#L89) 후 차트 전체 알파를 0.32→1로 180ms 바꾼다. 점 값만 바뀌는 경우는 이 조건에 들지 않는다. 일부 이벤트 계열 변경 때는 그래프를 스크롤해 보인다. |
| 탐색 | 선택된 날짜를 화면 상태에 반영한다. 실제 제스처는 Charts에 의존한다. | [구간별 도구 설명과 버튼](../../../rust/platform/macos/src/native/chart.rs#L327)을 둔다. [방향키](../../../rust/platform/macos/src/native/chart.rs#L245)는 버튼 포커스를 움직인다. 가로 드래그 중 연속으로 선택을 바꾸는 별도 경로는 찾지 못했다. |

**확인할 동작** — 포인트 하나만 바꾼 경우와 계열을 바꾼 경우를 나눠 비교한다. 포인터를 누른 채 세 구간을 가로지른 뒤 방향키와 Return으로 같은 범위를 선택한다. 선택선·설명·숫자·키보드 포커스가 같은 시점을 가리켜야 한다. 새 문서를 연 뒤에는 이전 보간값이 한 프레임도 들어오지 않아야 한다.

### 버튼과 시트

- Swift의 [메뉴 행](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/MenuBar/MenuInteractionStyle.swift#L35)은 hover 120ms, [설정 알약 버튼](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/SettingsComponents.swift#L387)은 140ms 강조와 0.97배 눌림이다. Rust는 [제공업체 카드](../../../rust/platform/macos/src/native/settings/providers.rs#L570)·[사용량 카드](../../../rust/platform/macos/src/native/settings/usage/dashboard.rs#L103)·[사이드바](../../../rust/platform/macos/src/native/settings/sidebar.rs#L217)에서 [현재 표시 중인 알파를 읽고 140ms 감속](../../../rust/platform/macos/src/native/button.rs#L217)으로 변경한다. 급하게 왕복해도 중간 밝기에서 이어진다. 같은 눌림 축소는 이 코드에 없다.
- Swift는 [제공업체 선택 시트](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProvidersSettingsView.swift#L62) 내부의 [연결 안내 상자](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/ProviderPickerView.swift#L167)에 위쪽 이동과 페이드 전환을 선언했다. Rust는 [AppKit의 시트 열기·닫기](../../../rust/platform/macos/src/native/settings/providers.rs#L620)를 쓴다. 안내 상자 선언만으로 Swift 시트 전체의 실제 이동 거리를 판단할 수 없다.
- [Swift 모바일 연결](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Settings/Panes/MobileSettingsSection.swift#L12)은 문서 안쪽 QR 영역을 위쪽 기준 0.97배에서 펼치고 0.5·0.86 스프링과 550ms 중앙 스크롤을 쓴다. [Rust](../../../rust/platform/macos/src/native/effects.rs#L397)는 NSAlert 시트의 보조 뷰에 [180ms 페이드와 250ms의 0.97→1 확대](../../../rust/platform/macos/src/native/settings/motion.rs#L57)를 준다. 화면 이동과 입력 포커스가 달라진다. 시트 닫기 후 원래 버튼으로 복귀하는지, 연결 도중 완료·취소·화면 전환이 겹치면 기존 시트가 남지 않는지 검증해야 한다.

## 8. 후속 확인 순서와 판정 한계

1. **입력부터 검증한다.** 정지 포인터, 100~140ms 클릭, 세로 경계, 메뉴 전후 카드, 완료 알림과 새로고침의 우선순위를 한 흐름으로 시험한다. 현재 그려진 링·버튼·명령의 서비스와 계정 범위가 일치해야 한다. 비공개 전환 후에는 기존 카드·이전 링크·지연 알림이 다시 나타나지 않아야 한다.
2. **다음으로 중간 프레임을 맞춘다.** 이 문서의 카드 알파, 숫자 글리프, 팔레트 방향을 같은 시각과 같은 화면에서 재비교한다. 본체는 정착 후 깊이 차이 1pt 이내, 한 번 반전한 표본은 2pt 이내를 회귀 기준으로 삼을 수 있다. 하드웨어 카메라 크기 보존과 정지 새로고침 표시는 유지할 개선 후보로 관리한다.
3. **실제 화면 전달을 측정한다.** 60·120Hz 화면에서 열림·반전·메뉴 추적·긴 카드 스크롤 중 표시 시각, 그리기 요청, 합성 프레임을 각각 기록한다. 종료 후 유휴·접힘·잠자기·숨김에는 지속 링크가 없어야 한다. 기기별로 내장 카메라와 외장 모니터, Dock 자동 숨김, 전체 화면과 Spaces 이동도 포함한다.
4. **동작 줄이기를 도중에 켜는 조건을 포함한다.** 이미 열린 노치·작업 표시·차트·시트의 효과가 정리되고 수치와 포커스는 유지돼야 한다. 다시 끈 뒤에는 현재 필요한 반복만 하나씩 시작해야 한다.

실행한 것은 [격리 렌더링과 상태 주입](motion/README.md), 경로 추적과 파일 대조다. 실제 사용자 환경에서의 클릭, 계정 전환, 알림·소리, 시스템 설정 변경, 프레임 누락률과 전력 소비는 판정을 보류한다. 앱 구현은 변경하지 않았다.
