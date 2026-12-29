# macOS 화면 비교

[결론](README.md) · [113개 동작](workflows.md) · [재현 절차](verification.md)

실제 앱의 뷰를 합성 데이터로 그린 원본 캡처다. 클릭하면 원본 크기로 열린다. Swift는 주로 설정 본문, Rust는 주로 사이드바를 포함한 창이다. 비교할 대상은 각 화면에서 읽고 할 수 있는 일이다. **양쪽에 같은 로그를 넣어 수치까지 비교한 화면은 첫 번째 쌍이다.** 나머지는 서로 다른 시험 상태다. 마지막은 Rust 안에서 크기만 바꾼 재현이다.

## 같은 1,200토큰을 읽을 때

| Swift · 7일간 토큰 구성 | Rust · 7일간 기기 기록 |
|---|---|
| [![미캐시 입력, 캐시 입력, 출력으로 나뉜 1.2K 막대](screens/usage-swift.png)](screens/usage-swift.png) | [![한도와 기간 카드, 한 색의 1.2K 막대와 모델·프로젝트·세션 선택](screens/usage-rust.png)](screens/usage-rust.png) |

- Swift에서는 미캐시 입력 600, 캐시 입력 400, 출력 200이 각각 50.0%, 33.3%, 16.7%로 보인다. 모델별로 쌓아 볼 수도 있다.
- Rust에서는 한도와 네 기간의 합계를 먼저 본다. 날짜를 선택해 모델·프로젝트·세션 등으로 좁힌다. 기본 막대에는 토큰 종류 구분이 없다.
- **같은 캐시 400이 33.3%와 40%로 표시되는 이유**는 분모다. Swift 범례의 점유율은 전체 1,200 중 400이다. Rust 상세의 캐시 적중률은 입력 1,000 중 400이다. 계산 차이로 보지 않았다.
- 왼쪽은 Swift의 실제 `UsageSettingsAnalytics`에 로컬 수집 결과를 연결하고 활동 조회만 빈 값으로 대체했다. 오른쪽은 번들 앱의 연동 시험이다. 상단의 원격 한도는 모의 값이며 수치 대조에서 제외한다.

## 노치에서 바로 확인할 때

| Swift · 가리킨 링의 카드 | Rust · 오른쪽에 펼친 노치 |
|---|---|
| [![오늘 사용량과 세 개의 한도 막대가 표시되는 카드](screens/notch-swift.png)](screens/notch-swift.png) | [![선택 서비스의 요약과 전체 갱신·설정·계정 버튼](screens/notch-rust.png)](screens/notch-rust.png) |

Swift는 오늘 토큰과 한도별 막대를 카드에 함께 표시한다. Rust는 갱신·설정·계정 버튼을 드러내서 찾기 쉽다. 다만 제목 아래 네 줄에 상태와 속도도 들어간다. 긴 한도 목록은 도움말이나 서비스 상세로 이동해야 한다. 이 캡처의 50%와 60%는 각각 다른 시험값이다.

## 서비스를 처음 연결할 때

| Swift · 추가 목록 | Rust · 미연결 상태와 이전 진입점 |
|---|---|
| [![Codex가 이미 있고 추가 버튼이 있는 목록](screens/services-swift.png)](screens/services-swift.png) | [![기록 이전과 서비스 전체 목록, 검색 필드](screens/services-rust.png)](screens/services-rust.png) |

Swift는 추가한 서비스부터 보여 주고 추가 시트를 별도로 연다. Rust는 빈 상태에서 이전과 새 연결이 같은 목록에 있다. **기존 기록을 가져올 계획이면 처음 로컬 서비스를 연결하기 전에 이전부터 진행**하는 편이 안전하다. 이미 시험판 기록이 있으면 두 저장소를 보존한 채 병합하는 동작을 찾지 못했다.

## Codex를 관리할 때

| Swift · 표시 설정 중심 | Rust · 연결 상태와 작업 중심 |
|---|---|
| [![계정 및 한도 표시와 분석 옵션 스위치](screens/codex-swift.png)](screens/codex-swift.png) | [![한도·속도·갱신·계정 이력과 계정 관리](screens/codex-rust.png)](screens/codex-rust.png) |

원본의 분석 표시 옵션 상당수는 진단으로 옮겼다. Rust의 계정 관리는 감시할 프로필과 새 CLI를 대상으로 한다. 기존 Codex 앱을 종료하고 다시 여는 원본의 계정 전환과 다르다.

## 노치 설정을 바꿀 때

| Swift · 스위치와 팝업 | Rust · 위치와 크기 선택, 나머지는 행별 동작 |
|---|---|
| [![위치, 크기, 동작을 설정하는 팝업](screens/controls-swift.png)](screens/controls-swift.png) | [![네 변과 세 크기가 펼쳐진 선택 영역](screens/controls-rust.png)](screens/controls-rust.png) |

위치와 크기는 Rust에서 선택지가 한 번에 보인다. 다른 항목은 변경 버튼을 눌러 순환하므로 다음 선택지를 미리 보기 어렵다. 오른쪽은 격리한 복사본에서 화면을 여는 시험 단계만 더해 캡처했다.

## 비용을 확인할 때

| Swift · 개요에서 연 Usage 상세 | Rust · 사용량에서 아래로 이동 |
|---|---|
| [![같은 시간축의 토큰 차트와 비용 차트 및 모델별 비용 소계](screens/cost-swift.png)](screens/cost-swift.png) | [![입출력·캐시 적중률·이전 기간 변화와 환산 비용](screens/cost-rust.png)](screens/cost-rust.png) |

Swift에는 기본 분석 탭과 다른 상세 경로가 있다. 두 차트에서 같은 구간을 고르고 어느 때 비용이 뛰었는지 확인한다. Rust에는 환산 비용·제외 모델·이전 기간 변화 등 수치가 남아 있다. 같은 형태의 비용 시계열과 오늘 시간별 보기는 찾지 못했다. 두 그림의 모델·토큰 수가 달라 금액 자체는 비교할 수 없다.

## Rust에서 작은 창으로 상세에 들어갈 때

| Rust · 872×604pt | Rust · 464×380pt |
|---|---|
| [![Bedrock 안내와 연결 행이 보이는 기본 창](screens/bedrock-regular.png)](screens/bedrock-regular.png) | [![위로 233포인트가 가려져 입력 항목부터 보이는 작은 창](screens/bedrock-small.png)](screens/bedrock-small.png) |

검색창을 비우고 제공업체 목록을 아래로 내린 뒤 AWS Bedrock을 열었다. 기본 창은 9pt, 작은 창은 233pt 내려간 상태다. 작은 창에서 위로 스크롤하면 ‘모든 서비스’, 서비스 이름, 비용 안내, 연결 버튼이 다시 보인다. **결제나 실제 서비스 요청은 하지 않았다.** 두 화면 모두 원본과 분리한 복사본에서 시험용 조작·위치 기록만 더했다.
