# 서비스 36–70의 응답 변환 검증

[복원 기준](../../../Documentation/RustRewrite/macOS-restoration/providers.md)과 [연결 항목](../contracts/resources/providers.json)을 대조했다. 모든 예제는 합성 자료다. 실계정, 사용자 로그인 저장소, 원격 서버와 유료 요청은 사용하지 않았다. 공식 앱의 최신 동작과 상품별 권한은 실계정에서 확인해야 한다.

## 확인 방법

저장소의 `rust`에서 실행한다.

```sh
CARGO_BUILD_JOBS=3 cargo test --locked -p coderim-providers --lib matrix::
```

[공통 검사](src/matrix.rs)는 HTTP 예제를 macOS와 Windows 프로필에서 실행한다. 실제 연결 전에 요청을 가로채 주소·순서와 응답을 대조한다. 첫 요청의 401, 403, 429, 500과 손상·빈 응답을 검사한다. 취소 시 호출이 없고 다른 계정 입력으로 다시 읽을 수 있는지 확인한다. 42·53번은 유료 동의가 없을 때 요청 수 0건을 확인한다. 별도 CLI 실행이나 실제 과금 승인은 검증하지 않았다.

[세부 검사](src/matrix/details.rs)는 추가 경계값과 직접 선택한 로컬 파일을 다룬다. 아래 예제 이름은 [합성 자료](tests/fixtures)의 JSON 파일명이다. 기준 시각은 2026년 1월 15일 12시 UTC다. 노치와 설정의 화면 검증은 [전체 검증 기준](../../../Documentation/RustRewrite/macOS-restoration/verification.md)에 따라 별도로 진행한다.

| 번호·ID | 연결 경로와 예제 | 대표값과 추가 확인 |
|---|---|---|
| 36 elevenlabs | 구독 API · billing | 문자 크레딧 30%. 분모가 없으면 수량과 다음 리셋만 남기고 미결제 상태를 표시한다. |
| 37 warp | GraphQL · editors | 요청 65%. 무제한 요청 수를 보존하고 만료 전 워크스페이스 보너스만 합산한다. |
| 38 windsurf | 구독 응답 · editors, 로컬 플랜 | 구독 일간 25%. 임시 SQLite의 UTF-16 플랜에서 일간 37.5%, 주간 100%. 구형 메시지·Flow·Flex 수치와 기한 경과를 대조한다. |
| 39 zed | 편집기 계정 · editors | 예측 50%. 무제한이면 비율을 비우고 결제 주기 46.8% 경과와 연체 표시를 분리한다. |
| 40 perplexity | 계정 크레딧 · accounts | 정기분 50%. 만료분을 빼고 구매분만 남으면 구매 행 하나만 표시한다. |
| 41 mimo | 웹 구독 · allowances, 로컬 사용량 | 월 24%와 20·15·35 CNY를 각각 현금·증정·총잔액으로 구분한다. 오래된 로컬 보고서는 날짜를 유지한다. |
| 42 doubao | 승인된 플랜 API · cloud | 세션 10%. 서명된 합성 조회와 미승인 차단을 대조한다. CLI 대체 연결은 검증하지 않았다. |
| 43 sakana | 구독과 종량제 명세 · statements | 5시간 25%. 가격과 기간별 1,230.50 USD를 보이고 보조 응답 503에서도 기본값을 유지한다. |
| 44 abacus | 조직과 결제 정보 · allowances | 크레딧 60%. 분모 0은 비율 미보고, 결제 정보 503은 부분 결과다. |
| 45 mistral | Vibe·명세·지갑 · statements | 월간 25%. 명세 3건과 90 EUR 가용액을 분리한다. |
| 46 deepseek | 잔액 API · subscriptions, 사용량·비용 파일 | 3.75 USD와 CNY를 분리한다. 월간 합계 중복, 요청·토큰·키 수, 비용 통화 혼합과 파일 누락을 검사한다. |
| 47 deepinfra | 결제 현황·월별 지출 · billing | 기본 9.75 USD. 분모가 있으면 결제 주기 75%. 정지 사유와 미납액을 분리하고 월별 조회 실패를 표시한다. |
| 48 codebuff | 사용량과 주간 구독 · editors | 크레딧 10%. 한도 미보고, 자동 충전 끔, 잔여량, 주간 리셋을 구별한다. |
| 49 crof | 일간 요청 · platform | 요청 98%. 시카고 자정은 이 예제의 UTC 06시다. 한도 0에서는 비율을 비운다. |
| 50 venice | 결제 잔액 · platform | DIEM 40%. USD 우선 계정의 소비 불가와 할당량 미보고를 구분한다. |
| 51 qoder | 개인·공유 크레딧 · accounts | 30/150 크레딧. 0/0과 서버가 보고한 14.5%를 구별한다. |
| 52 stepfun | 플랜과 사용률 · allowances | 5시간 38%, 월 크레딧 80%. 리셋이 없어도 보고된 주간 비율은 유지한다. |
| 53 bedrock | 승인된 Cost Explorer·CloudWatch · cloud | USD 월 예산 25%. 다른 통화에는 USD 예산을 적용하지 않는다. 14일 보조 조회는 승인 후에만 실행한다. |
| 54 groq | 조직 지표 · subscriptions, 콘솔 활동 파일 | 분당 요청 75건. 별도 보고서에서 캐시를 중복 합산하지 않고 최대 20개 모델과 날짜·비용을 유지한다. |
| 55 llmproxy | 지정한 프록시 · billing | 최저 잔여 기준 75% 사용. 요약이 없을 때 10건·24토큰·5 USD, 요청 상위 3개와 가장 이른 미래 리셋을 확인한다. |
| 56 litellm | 지정한 게이트웨이 · billing | 개인 예산 25%. 선택 팀과 키 지출을 별개 항목으로 표시한다. |
| 57 deepgram | 프로젝트별 분석 · platform | 지정 프로젝트 75건. 최대 32개 프로젝트까지 기간·입출력·문자·세 종류의 시간을 구분하며 일부 거절 시 부분 표시한다. |
| 58 poe | 잔액·포인트 내역 · platform | 123포인트. 5×100건 중 중복 4건을 빼고 부분 표시한다. UTC 오늘·7일·30일과 실제 비용, 유형·모델·최근 3건을 확인한다. |
| 59 chutes | 구독과 추가 할당량 · billing | 4시간 20%. 명시적 비활성은 상태로 남기고 한도로 환산하지 않는다. |
| 60 neuralwatt | 구독 할당량 · billing | 에너지 20%, 잔액 14 USD. 차단된 키에 지출 분모가 없으면 비율을 만들지 않는다. |
| 61 clawrouter | 월 원장 및 경로 · platform | 원장 25%, 실제 비용 2.30 USD. 원장 지출이 없으면 예산 사용률을 만들지 않는다. 실비순 20개 경로를 확인한다. |
| 62 longcat | 활성 팩·Fuel Pack · allowances | 토큰 35%. 사용량 미보고는 부분 표시하고 연료 팩의 가장 이른 만료를 유지한다. |
| 63 sub2api | 지정한 게이트웨이 · platform | 일간 12.5%. 5시간 리셋과 오늘·전체 실비 및 요청·토큰을 구분한다. |
| 64 wayfinder | 루프백 게이트웨이 · editors | 상태 ok. 30일 32,000토큰과 절감액·절감률, 경로 상위 5개, 누적 가중평균 12ms를 구분한다. |
| 65 zenmux | 구독과 선택적 종량제 잔액 · billing | 5시간 flow 40%. 계정 상태와 잔액 통화 불일치·거절에도 주간 할당량을 유지한다. |
| 66 aiand | 30일 로그 · billing | 1.50 USD. 반복 페이지에서 중단하고 통화별 합계와 10×100건 상한을 검증한다. |
| 67 zoommate | 크레딧 상태·사용 내역 · allowances | 80%와 초과분을 분리한다. 오늘·30일 집계는 삭제·중복 내역을 제외한다. 무제한·미보고·실제 0을 구분한다. |
| 68 xai | 팀 잔액·비용 시계열 · platform | 잔액 12.50 USD와 30일 비용 1.01 USD. 잘못된 시각은 건너뛰고 부분 표시한다. |
| 69 notion | 선택 워크스페이스 · allowances | 이동 구간 80%. 70/50 크레딧은 140%로 보존한다. 월간과 해당 없음 상태를 확인한다. |
| 70 ibmbob | 인스턴스와 팀 예산 · billing | 단일 팀 50%. 두 팀 80/200 Bobcoins와 가장 이른 리셋을 대조한다. 분모 누락 시 사용 합계만, 팀 누락 시 확인한 팀만 남긴다. |

## 로컬 파일의 한계

- [로컬 리더](src/reports.rs)는 직접 지정한 절대 경로만 사용한다. 일반 파일은 JSON 8MiB 이하, Windsurf는 `Windsurf/User/globalStorage/state.vscdb`의 `windsurf.settings.cachedPlanInfo` 1MiB 이하 한 건 또는 해당 값의 JSON이다. 연결 정보나 브라우저 세션을 가져오지 않는다.
- MiMo의 `windows.today`, `windows.week`, `windows.all_time`은 로컬 토큰 집계다. `updated_at`이 있으면 원래 시각을 보존한다. 이 자료만으로 구독 한도를 계산하지 않는다.
- [콘솔 리더](src/reports/console.rs)는 Groq의 일별 `data` 또는 DeepSeek의 월별 `days`와 키별 `series` 구조를 읽는다. 보고서 생성이나 콘솔 로그인은 수행하지 않는다. 파일을 구할 수 있는지는 미검증이다. DeepSeek의 추적 식별자는 중복 키 수 계산에만 쓰며 공개 스냅샷에는 수량만 남긴다.
- Groq·DeepSeek의 API 입력과 보고서를 함께 설정하면 API 측정에 별도 보고서 세부 정보를 붙인다. 사용자가 두 출처가 같은 계정인지 확인해야 한다. 여러 통화의 합계는 분리하고 하나의 통화로 표시할 수 없을 때는 비용 차트를 합치지 않는다. 측정 시각은 새로고침만으로 갱신하지 않는다.

## 노치 공통 화면 검증

[AppKit 조합 검사](../../platform/macos/src/native/smoke/notch/matrix.rs)는 네 변·세 크기·세 컨트롤 위치·동작 줄이기 두 상태의 72개 조합에 각각 빈 목록, 한 개, 한 페이지 분량, 한 페이지와 한 개, 70개를 순서대로 적용한다. 각 조합에서 실제 패널의 숨김·호버·항상 표시, 키 포커스 유지, 투명 영역 클릭 통과, 접근성 대상과 페이지 전환을 검사한다.

```sh
CODERIM_MACOS_TEST_CAPTURE_DIR="$(mktemp -d)" CARGO_BUILD_JOBS=3 cargo run --locked -p coderim-macos --example lifecycle -- --self-test
```

2배율 화면 한 대에서 360개 사례를 통과했다. 애니메이션 중간값은 같은 그리기 함수에 경과 시간 80ms를 넣어 확인했다. 실제 화면 갱신 주기별 성능, 다른 배율의 실제 모니터와 디스플레이 교체는 별도 장비에서 확인해야 한다.
