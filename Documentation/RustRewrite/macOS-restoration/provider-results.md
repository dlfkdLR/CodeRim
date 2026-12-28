# 서비스 70개 복원 결과

[서비스별 목표](providers.md) · [원본과의 차이](../macOS-comparison/providers.md) · [검증 기준](verification.md) · [연결 항목](../../../rust/crates/contracts/resources/providers.json)

**실제 macOS 앱에서 AppKit 조작 308건을 확인했다.** 서비스 70개가 각각 한 번씩 검증 결과에 포함됐다. 사용·잔여 수량 54개는 정수값과 단위, 사용량과 잔여량의 구분까지 일치했다. **실계정 연결은 0건**이다. 표의 측정값은 모두 합성 표본에서 나왔다.

## 표를 읽는 방법

- [화면 검사](../../../rust/apps/desktop/src/engine/flow.rs)는 임시 홈에서 서비스 선택·연결·해제 등을 실행했다. 어댑터 68개의 변환 결과와 Codex 60%·Claude Code 35%의 별도 표본을 사용했다. [대조 도구](../../../rust/compat/catalog.py)가 설정·링에 쓰이는 값과 CLI 출력을 검사했다. 54개는 대조한 **수량 항목 수**다. 추가 예외는 아래의 응답 검사와 로컬 시험에서 확인했다.
- [응답 검사](../../../rust/crates/providers/src/matrix.rs)는 HTTP를 쓰는 67개 서비스에서 전송 직전 요청을 가로챘다. 첫 표본에는 인증·권한 거절, 요청 제한, 서버 오류, 빈 응답, 손상, 취소와 계정 입력 교체를 적용했다. Codex·Claude·JetBrains는 임시 프로세스나 파일을 썼다. 13·42·53번은 동의 전 전송 0건과 승인 후 합성 응답을 확인했다. 실제 과금 요청은 0건이다.
- **파일**은 사용자가 선택한 자료다. [01–35의 요약 파일 11종](../../../rust/crates/providers/usage-reports.md)은 네트워크 조회를 대체한다. [36–70의 파일](../../../rust/crates/providers/provider-checks-36-70.md) 중 Windsurf·MiMo는 로컬 자료만 읽고, DeepSeek·Groq는 API 결과에 파일 내역을 더할 수도 있다. 브라우저 로그인 정보 수집과 보고서 자동 생성은 지원하지 않는다.
- 경로 링크는 기본 표본이나 해당 로컬 판독기로 연결된다. 추가 경계값은 [01–35 시험](../../../rust/crates/providers/src/matrix/restoration.rs)과 [36–70 시험](../../../rust/crates/providers/src/matrix/details.rs)에 있다. 마지막 열은 남은 실환경 확인 항목 또는 현재 지원 범위다.

## 01–11 · Codex부터 Ollama Local까지

| 서비스와 ID | 확인 경로·표본 | 격리 검사에서 확인한 결과 | 남은 확인·제약 |
|---|---|---|---|
| 01 Codex `codex` | [앱·CLI](../../../rust/crates/providers/src/codex.rs) | 가장 많이 쓴 한도와 Pro의 5시간 예외를 확인했다. 추가 한도와 초기화 크레딧은 독립 표시했다. 다른 계정을 미리 볼 때 기존 선택과 발행값을 유지했다. | 실제 앱 전환과 계정별 기기 합계 지연 |
| 02 Claude Code `claude` | [상태 줄](../../../rust/crates/providers/src/claude.rs) | 5시간·주간 중 더 많이 쓴 한도를 골랐다. 15분 초과 또는 리셋 도달 시 오래됨으로 표시했다. | 실제 도구의 상태 줄 연결과 첫 응답 |
| 03 GitHub Copilot `copilot` | [토큰·기기 코드](../../../rust/crates/providers/tests/fixtures/tools.json) | 프리미엄 85% 사용·3회 잔여를 우선했다. 월초 리셋은 28~31일에 맞췄다. | 등록한 OAuth 클라이언트와 기기 승인 필요 |
| 04 Cursor `cursor` | [계정·파일](../../../rust/crates/providers/tests/fixtures/tools.json) | Auto 0%와 API 미보고, 개인·팀 지출을 분리했다. 명시된 무제한은 문구로 표시했다. | 설치 앱·웹 로그인 자동 가져오기 미지원 |
| 05 Grok `grok` | [CLI 토큰·파일](../../../rust/crates/providers/tests/fixtures/tools.json) | 크레딧 소진율을 우선하고 없으면 상품별 비율을 썼다. 첫 사용 전 주간 0%도 확인했다. | CLI·웹 계정 자동 전환 미지원 |
| 06 OpenCode Go `opencode` | [Go 키](../../../rust/crates/providers/tests/fixtures/tools.json) | 5시간 11%가 먼저다. 주간만 있으면 주간 42%를 표시하고 Zen과 구별했다. | 실제 Go·Zen 동시 구독 |
| 07 Command Code `commandcode` | [조직 API](../../../rust/crates/providers/tests/fixtures/tools.json) | 월간 25%와 5시간 한도를 구분했다. 사용액이 없으면 15크레딧만 남겼다. | 조직별 주간 한도와 지급 주기 |
| 08 GLM `glm` | [리전 API·파일](../../../rust/crates/providers/tests/fixtures/tools.json) | 순서가 뒤섞여도 5시간·주간·MCP 순으로 표시했다. 중국 조직의 13.50 CNY도 분리했다. | 조직·프로젝트 쌍의 실제 조회 권한 |
| 09 Ollama Cloud `ollama` | [Cloud 키](../../../rust/crates/providers/tests/fixtures/tools.json) | macOS의 환경 키 우선순위와 주간 0% 대표값을 확인했다. 모델별 요청 수도 유지했다. | 저장 키와 환경 키가 다른 실제 계정 |
| 10 Antigravity `gemini` | [Code Assist·파일](../../../rust/crates/providers/tests/fixtures/tools.json) | Antigravity 그룹의 주간 95%와 리셋을 모델별 결과와 함께 표시했다. | 연결한 경로가 그룹을 제공하지 않으면 파일 필요 |
| 11 Ollama Local `ollama-local` | [로컬 데몬](../../../rust/crates/providers/tests/fixtures/tools.json) | 실행 3개를 모델명 2개로 요약했다. 빈 목록은 0개이고 한도 비율은 없다. | 실행 중인 실제 데몬의 중복 모델과 메모리 |

## 12–20 · OpenAI부터 Fireworks까지

| 서비스와 ID | 확인 경로·표본 | 격리 검사에서 확인한 결과 | 남은 확인·제약 |
|---|---|---|---|
| 12 OpenAI `openai` | [관리·잔액 API](../../../rust/crates/providers/tests/fixtures/platform.json) | 기본 30일과 지정한 7일, 비용·요청·토큰·캐시를 구분했다. 프로젝트 권한 거절 시 계정 잔액으로 넘어가지 않았다. | 관리 키 범위와 실제 지급액 만료 |
| 13 Azure OpenAI `azureopenai` | [승인 후 배포 API](../../../rust/crates/providers/tests/fixtures/cloud.json) | 동의 전 차단했다. 성공 시 배포명과 확인된 모델 또는 검증 상태만 표시했다. | 실제 모델 호출은 비용 발생 가능 |
| 14 ClinePass `clinepass` | [구독 API](../../../rust/crates/providers/tests/fixtures/platform.json) | 5시간·주간·월간 순서로 정리했다. 중복은 마지막 값을 쓰며 앞뒤 어느 쪽이 잘못돼도 거부했다. | 실제 중복 유형과 리셋 형식 |
| 15 OpenCode `opencode-zen` | [Zen 워크스페이스](../../../rust/crates/providers/tests/fixtures/editors.json) | 구독 5시간 32%와 종량제 월간 50%·잔액 2.47 USD를 구분했다. | 워크스페이스별 결제 방식 |
| 16 Alibaba `alibaba` | [Coding Plan API](../../../rust/crates/providers/tests/fixtures/token_plans.json) | 5시간 8회 사용·12회 잔여와 주간·30일을 분리했다. 플랜만 있는 경우도 확인했다. | 리전별 만료 직전의 실제 전환 시점 |
| 17 Alibaba Token Plan `alibabatokenplan` | [게이트웨이·파일](../../../rust/crates/providers/tests/fixtures/token_plans.json) | 팀 250/1,000크레딧과 개인 5시간 25%·주간 70%를 구분했다. | CLI 계정 자동 연결 미지원. 지역과 개인·팀을 직접 선택 |
| 18 Qwen Cloud `qwencloud` | [개인 게이트웨이](../../../rust/crates/providers/tests/fixtures/token_plans.json) | 5시간 25%·주간 60%를 확인했다. 보조 응답 손상·일시 장애는 부분 결과로 처리했다. | 개인 주기와 30일 총량의 실제 응답 |
| 19 Droid `factory` | [결제 API](../../../rust/crates/providers/tests/fixtures/subscriptions.json) | Standard·Core 및 구형 Premium을 분리했다. 신뢰할 분모가 없으면 123토큰만 표시했다. | 신·구 상품의 허용량과 초과 과금 |
| 20 Fireworks `fireworks` | [계정 청구 API](../../../rust/crates/providers/tests/fixtures/billing.json) | 30일 4.00 USD와 9.10 EUR를 따로 합산했다. 계정 404는 재선택 안내로 연결했다. | 후보 자동 검색 미지원. 활성 계정 ID 재입력 필요 |

## 21–30 · Gemini부터 JetBrains AI까지

| 서비스와 ID | 확인 경로·표본 | 격리 검사에서 확인한 결과 | 남은 확인·제약 |
|---|---|---|---|
| 21 Gemini `gemini-cli` | [Code Assist·파일](../../../rust/crates/providers/tests/fixtures/tools.json) | Pro·Flash·Flash Lite별 최저 잔여와 해당 모델의 일간 리셋을 보존했다. | 실제 Google 로그인 필요. API 키·Vertex AI는 별도 |
| 22 Devin `devin` | [조직 API](../../../rust/crates/providers/tests/fixtures/subscriptions.json) | 일간 숨김과 주간 75%를 확인했다. 1.23 USD만 있으면 한도 비율을 만들지 않았다. | 조직 ID 또는 슬러그별 접근 권한 |
| 23 MiniMax `minimax` | [플랜 API·파일](../../../rust/crates/providers/tests/fixtures/subscriptions.json) | 모델별 한도와 포인트에 청구 내역을 더했다. 오늘 300·30일 450토큰, 통화별 현금과 상위 모델을 확인했다. | 플랜에 청구 내역이 없으면 별도 파일 필요 |
| 24 Manus `manus` | [크레딧 API](../../../rust/crates/providers/tests/fixtures/accounts.json) | 월간 45%·110크레딧 잔여와 일간·전체·무료분을 분리했다. 누락된 리셋은 비웠다. | 실제 월간·일간 갱신 순서 |
| 25 Kimi Code `kimi` | [API·파일](../../../rust/crates/providers/tests/fixtures/subscriptions.json) | 주간 30%·3시간 60%·월 전체 20%를 확인했다. 리셋과 비율이 같은 Code 주간은 중복 제거했다. | CLI·웹 로그인 자동 이전 미지원 |
| 26 Kilo `kilo` | [크레딧·Pass API](../../../rust/crates/providers/tests/fixtures/editors.json) | 기본 60%를 Pass 20%보다 앞에 표시했다. 총량 0과 미보고, 보너스·자동 충전·갱신을 구분했다. | 실제 팀의 자동 충전 설정 |
| 27 Kiro `kiro` | [프로필 API·파일](../../../rust/crates/providers/tests/fixtures/editors.json) | 기본·보너스 중복 합산을 막았다. 보너스 만료, 컨텍스트 구성과 초과 비용 1.61 USD를 확인했다. | CLI 자동 실행 미지원. 컨텍스트는 자료 필요. 관리 주소는 안내문에 표시 |
| 28 Vertex AI `vertexai` | [Cloud Monitoring](../../../rust/crates/providers/tests/fixtures/cloud.json) | 프로젝트·지표·지역이 맞는 24시간 사용/한도 30/100을 남기고 불일치 쌍은 제외했다. | 프로젝트별 모니터링 권한 |
| 29 Augment `augment` | [계정·Auggie 파일](../../../rust/crates/providers/tests/fixtures/editors.json) | 월 기본분보다 명시된 유효 총량을 우선했다. 구독만 실패하면 부분 결과, 잔액만 있으면 75크레딧으로 표시했다. | Auggie 자동 실행 미지원 |
| 30 JetBrains AI `jetbrains` | [IDE 옵션 XML](../../../rust/crates/providers/src/jetbrains.rs) | 자동 탐색 50%와 직접 지정 25%를 구분했다. 5분 초과·미래 60초 초과·리셋 도달을 확인했다. | 여러 실제 IDE의 설치 위치와 파일 갱신 |

## 31–40 · Moonshot / Kimi Open Platform부터 Perplexity까지

| 서비스와 ID | 확인 경로·표본 | 격리 검사에서 확인한 결과 | 남은 확인·제약 |
|---|---|---|---|
| 31 Moonshot / Kimi Open Platform `moonshot` | [리전 API](../../../rust/crates/providers/tests/fixtures/billing.json) | 국제 30 USD와 중국 19 CNY를 구분했다. 중국 현금 부족 1 CNY는 따로 표시하고 비율은 비웠다. | 실제 리전 변경 시 해당 키 재입력 |
| 32 Amp `amp` | [API·CLI 파일](../../../rust/crates/providers/tests/fixtures/editors.json) | Agent 68%·Orb 75%·무료 50% 순서를 확인했다. 구독 리셋과 워크스페이스별 잔액을 분리했다. | CLI·웹 자동 조회 미지원 |
| 33 T3 Chat `t3chat` | [구독 API](../../../rust/crates/providers/tests/fixtures/accounts.json) | Base 4시간 48%와 월간 6%를 구분했다. 월간만 있으면 Base를 채우지 않았다. | 실제 초과분 리셋 |
| 34 Synthetic `synthetic` | [한도 API](../../../rust/crates/providers/tests/fixtures/platform.json) | 5시간 25%·주간 15%·시간당 검색 70%와 근거가 있는 주간 22/100 USD를 확인했다. | 실제 상품별 금액 필드 제공 여부 |
| 35 OpenRouter `openrouter` | [키·Activity API](../../../rust/crates/providers/tests/fixtures/platform.json) | 충전·사용·잔여·요청 속도를 분리했다. 30일 중복 제거 후 44토큰·3건, 월간 미보고 시 누적액 대체 없음. | 활동 내역은 공식 호스트와 관리 키 필요 |
| 36 ElevenLabs `elevenlabs` | [구독 API](../../../rust/crates/providers/tests/fixtures/billing.json) | 문자 크레딧 30%를 확인했다. 분모 누락 시 수량과 리셋만 남기고 미결제를 별도로 표시했다. | 등급별 문자 한도와 결제 상태 |
| 37 Warp `warp` | [GraphQL](../../../rust/crates/providers/tests/fixtures/editors.json) | 요청 65%와 무제한의 실제 요청 수를 구분했다. 만료 전 워크스페이스 보너스만 합산했다. | 워크스페이스별 보너스 만료 |
| 38 Windsurf `windsurf` | [구독·로컬 캐시](../../../rust/crates/providers/tests/fixtures/editors.json) | 구독 일간 25%, 선택한 임시 SQLite의 일간 37.5%·주간 100%와 구형 메시지·Flow·Flex 수량을 확인했다. | 플랜 캐시 한 항목 또는 JSON을 직접 지정 |
| 39 Zed `zed` | [편집기 계정](../../../rust/crates/providers/tests/fixtures/editors.json) | 예측 50%와 결제 주기 46.8% 경과·종료 시각을 분리했다. 무제한 비율은 비웠다. | 실제 연체와 예측 무제한 계정 |
| 40 Perplexity `perplexity` | [계정 크레딧](../../../rust/crates/providers/tests/fixtures/accounts.json) | 정기분 50%와 구매·보너스를 분리했다. 만료분 제외 후 구매분만 있으면 한 행만 남겼다. | 실제 구매분과 보너스의 만료 순서 |

## 41–50 · Xiaomi MiMo부터 Venice까지

| 서비스와 ID | 확인 경로·표본 | 격리 검사에서 확인한 결과 | 남은 확인·제약 |
|---|---|---|---|
| 41 Xiaomi MiMo `mimo` | [웹 구독·파일](../../../rust/crates/providers/tests/fixtures/allowances.json) | 월 24%와 현금 20·증정 15·총액 35 CNY를 구분했다. 오래된 로컬 토큰에는 원래 시각을 표시했다. | 파일은 로컬 토큰 전용. 구독 한도를 추정하지 않음 |
| 42 Doubao `doubao` | [승인 후 플랜 API](../../../rust/crates/providers/tests/fixtures/cloud.json) | 서명한 합성 요청에서 세션 10%를 확인했다. 일반 갱신과 미승인 요청을 차단했다. | CLI 대체 연결 미지원. Coding·Agent·팀별 실계정 미검증 |
| 43 Sakana AI `sakana` | [구독·종량제 명세](../../../rust/crates/providers/tests/fixtures/statements.json) | 5시간 25%와 기간별 지출 1,230.50 USD를 분리했다. 보조 조회 503에도 기본 한도를 유지했다. | 실제 플랜 가격과 명세 지연 |
| 44 Abacus AI `abacus` | [조직·결제 정보](../../../rust/crates/providers/tests/fixtures/allowances.json) | 크레딧 60%를 확인했다. 분모 0은 비율 미보고, 결제 정보 503은 부분 결과로 구분했다. | 조직별 결제일 |
| 45 Mistral `mistral` | [Vibe·명세·지갑](../../../rust/crates/providers/tests/fixtures/statements.json) | 월간 25%와 명세 3건·가용액 90 EUR를 분리했다. 토큰과 캐시도 구분했다. | Vibe와 API의 별도 권한, 실제 청구일 |
| 46 DeepSeek `deepseek` | [잔액 API·파일](../../../rust/crates/providers/tests/fixtures/subscriptions.json) | USD·CNY 잔액과 월간 요청·토큰·비용·키 수를 분리했다. 보고서 중복과 누락도 확인했다. | 콘솔 내역 자동 수집 미지원. 두 출처의 계정 일치 확인 필요 |
| 47 DeepInfra `deepinfra` | [결제·월별 지출 API](../../../rust/crates/providers/tests/fixtures/billing.json) | 결제 주기 75%와 미납액·가용액·정지 사유를 분리했다. 월간 조회 실패를 표시했다. | 실제 정지 해제와 월말 반영 시각 |
| 48 Codebuff `codebuff` | [사용량·선택 구독](../../../rust/crates/providers/tests/fixtures/editors.json) | 기본 크레딧 10%와 주간 리셋·자동 충전 끔·잔여량을 구분했다. 분모 누락 시 수량만 남겼다. | 주간 구독 정보 제공 여부 |
| 49 Crof `crof` | [일간 요청 API](../../../rust/crates/providers/tests/fixtures/platform.json) | 요청 98%와 시카고 현지 자정 리셋을 확인했다. 한도 0이면 비율을 비웠다. | 실제 일광 절약 시간 전환일 |
| 50 Venice `venice` | [결제 잔액 API](../../../rust/crates/providers/tests/fixtures/platform.json) | DIEM 40%와 USD 우선 계정의 소비 불가를 구분했다. 할당량이 있을 때만 비율을 계산했다. | 계정별 활성 결제 통화 변경 |

## 51–60 · Qoder부터 Neuralwatt까지

| 서비스와 ID | 확인 경로·표본 | 격리 검사에서 확인한 결과 | 남은 확인·제약 |
|---|---|---|---|
| 51 Qoder `qoder` | [개인·공유 크레딧](../../../rust/crates/providers/tests/fixtures/accounts.json) | 개인·공유분 합계 30/150을 확인했다. 0/0과 서버가 보고한 비율 14.5%를 구분했다. | 지역별 공유분 배분 |
| 52 StepFun `stepfun` | [플랜·사용률 API](../../../rust/crates/providers/tests/fixtures/allowances.json) | 5시간 38%와 월 크레딧 80%를 분리했다. 리셋이 없어도 주간 비율은 유지했다. | 장치별 접근과 실제 갱신 주기 |
| 53 AWS Bedrock `bedrock` | [승인 후 비용·지표 API](../../../rust/crates/providers/tests/fixtures/cloud.json) | USD 월 예산 25%를 확인했다. 다른 통화에는 예산 비율을 적용하지 않았다. 동의 전에는 14일 보조 조회도 차단했다. | Cost Explorer·CloudWatch 권한과 실제 과금 |
| 54 Groq `groq` | [조직 지표·파일](../../../rust/crates/providers/tests/fixtures/subscriptions.json) | 분당 75건과 별도 보고서의 날짜·비용·모델 상위 20개를 분리했다. 캐시 토큰은 한 번만 합산했다. | 콘솔 자동 수집 미지원. API와 파일의 계정 일치 확인 필요 |
| 55 LLM Proxy `llmproxy` | [지정 프록시](../../../rust/crates/providers/tests/fixtures/billing.json) | 최저 잔여 기준 사용률 75%, 상위 3개와 가장 이른 미래 리셋을 확인했다. 요약이 없으면 10건·24토큰·5 USD로 합산했다. | 설치 버전별 요약 필드 |
| 56 LiteLLM `litellm` | [지정 게이트웨이](../../../rust/crates/providers/tests/fixtures/billing.json) | 개인 예산 25%와 선택한 팀·키별 지출을 분리했다. | 배포별 권한과 실제 키 예산의 알림 제외 여부 |
| 57 Deepgram `deepgram` | [프로젝트 분석 API](../../../rust/crates/providers/tests/fixtures/platform.json) | 지정 프로젝트 75건과 입출력·문자·오디오·청구·에이전트 시간을 구분했다. 일부 거절 시 부분 결과다. | 최대 32개 프로젝트. 초과분은 전체 합계에서 빠짐 |
| 58 Poe `poe` | [잔액·포인트 내역](../../../rust/crates/providers/tests/fixtures/platform.json) | 123포인트와 UTC 오늘·7일·30일 집계, 상위 모델·유형·최근 3건을 확인했다. 중복 4건을 제외했다. | 최대 5페이지×100건. 상한 도달 시 부분 결과 |
| 59 Chutes `chutes` | [구독·추가 한도](../../../rust/crates/providers/tests/fixtures/billing.json) | 4시간 20%와 추가 구간을 분리했다. 명시적 비활성은 상태로 표시했다. | 월간·추가 상품별 단위 |
| 60 Neuralwatt `neuralwatt` | [구독·잔액 API](../../../rust/crates/providers/tests/fixtures/billing.json) | 에너지 20%와 14 USD 잔액을 구별했다. 차단된 키에 분모가 없으면 비율을 만들지 않았다. | 실제 키별 한도와 월 지출 |

## 61–70 · ClawRouter부터 IBM Bob까지

| 서비스와 ID | 확인 경로·표본 | 격리 검사에서 확인한 결과 | 남은 확인·제약 |
|---|---|---|---|
| 61 ClawRouter `clawrouter` | [월 원장·경로 API](../../../rust/crates/providers/tests/fixtures/platform.json) | 예산 사용률 25%와 실비 2.30 USD를 분리했다. 성공·실패와 실비순 상위 20개 경로를 확인했다. | 원장 지출 누락 시 예산 비율 미표시 |
| 62 LongCat `longcat` | [활성 팩·Fuel Pack](../../../rust/crates/providers/tests/fixtures/allowances.json) | 토큰 35%와 가장 이른 연료 팩 만료를 표시했다. 사용량 미보고는 부분 결과로 남겼다. | 여러 팩의 실제 갱신과 소진 순서 |
| 63 sub2api `sub2api` | [지정 게이트웨이](../../../rust/crates/providers/tests/fixtures/platform.json) | 일간 12.5%와 5시간 리셋을 유지했다. 오늘과 전체의 실비·요청·토큰을 나눴다. | 설치 버전별 실비 제공 여부 |
| 64 Wayfinder `wayfinder` | [로컬 게이트웨이](../../../rust/crates/providers/tests/fixtures/editors.json) | 30일 32,000토큰과 절감액·절감률, 상위 5개 경로를 확인했다. 누적 가중평균 결정 시간은 12ms였다. | 실제 게이트웨이의 집계 기간 |
| 65 ZenMux `zenmux` | [구독·선택 잔액 API](../../../rust/crates/providers/tests/fixtures/billing.json) | 5시간 flow 40%와 계정 상태를 구분했다. 잔액 통화 불일치나 거절에도 주간 한도를 유지했다. | 종량제 잔액 권한과 결제 통화 |
| 66 ai& `aiand` | [30일 사용 로그](../../../rust/crates/providers/tests/fixtures/billing.json) | 1.50 USD와 통화별 합계를 확인했다. 반복 페이지에서 중단하고 부분 결과를 표시했다. | 최대 10페이지×100건. 상한 이후 내역 미포함 |
| 67 ZoomMate `zoommate` | [크레딧·사용 내역](../../../rust/crates/providers/tests/fixtures/allowances.json) | 80%와 초과분, 무제한·미보고·0을 구별했다. 오늘·30일 집계에서 삭제·중복 내역을 제외했다. | 실제 이력의 연속성과 사용 속도 |
| 68 xAI `xai` | [팀 잔액·비용 API](../../../rust/crates/providers/tests/fixtures/platform.json) | 선불 12.50 USD와 UTC 오늘 포함 30일 비용 1.01 USD를 나눴다. 잘못된 시각은 제외하고 부분 표시했다. | 팀별 청구 권한과 최종 일자 반영 |
| 69 Notion AI `notion` | [워크스페이스](../../../rust/crates/providers/tests/fixtures/allowances.json) | 이동 구간 80%, 월간·해당 없음을 구분했다. 70/50크레딧의 실제 사용률 140%를 유지했다. | 실제 워크스페이스 상품별 적용 여부 |
| 70 IBM Bob `ibmbob` | [인스턴스·팀 예산](../../../rust/crates/providers/tests/fixtures/billing.json) | 두 팀 합계 80/200 Bobcoins와 가장 이른 리셋을 확인했다. 분모가 빠지면 사용 합계만 표시했다. | 팀 누락 시 확인된 팀만 집계. 전체 권한 필요 |
