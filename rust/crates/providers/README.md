# 서비스 한도 수집기

[서비스 목록과 연결 설정](../contracts/resources/providers.json) · [이전 버전의 경로](../../../Documentation/RustRewrite/providers.md) · [인수 기준](../../../Documentation/RustRewrite/acceptance.md#m6)

데스크톱은 선택한 계정의 설정으로 `Request`를 만들고 별도 작업 스레드에서 [fetch](src/lib.rs)를 호출한다. 호출마다 같은 계정 안에서만 필요한 보조 조회를 실행한다. 앱은 계정 변경 취소와 캐시 무효화, 재시도, 결과 공개를 담당한다. CLI는 저장된 공개 스냅샷만 읽는다.

- [카탈로그](../contracts/resources/providers.json)의 `fields`에 입력 이름, `guide`와 `guide_ko`에 연결 안내, `units`에 허용 표시 단위가 있다. 이름이 달라도 저장된 ID는 유지한다. `gemini`는 Antigravity, `gemini-cli`는 Gemini CLI, `opencode`는 Go, `opencode-zen`은 Zen이다.
- `azureopenai`, `bedrock`, `doubao`는 각각 과금 가능성이 있다. 기본값인 `allow_paid = false`에서는 클라이언트를 만들기 전에 중단한다. 유료 연결 없이도 아래의 합성 검사를 재현할 수 있다.
- HTTP 응답은 4 MiB, 하나의 갱신 작업은 20초로 제한한다. 리디렉션은 따라가지 않는다. 루프백만 평문 HTTP를 허용한다. 기본 오류 분류는 인증 필요, 접근 거부, 요청 제한, 일시 이용 불가, 지원하지 않음, 유료 동의 필요, 대기, 잘못된 응답, 취소다. 원문 오류를 화면에 보내지 않는다.
- 상한이 없는 통화·수량과 실제 0을 구분한다. 기간이 불분명하면 길이를 추정하지 않는다. 로컬 파일의 측정 시각과 HTTP 조회 시각은 별도로 유지한다.
- 연결 대상은 키보다 먼저 설정한다. 리전, 프로필 ARN 또는 API 주소를 바꾸거나 기본값으로 되돌리면 앱은 기존 키를 제거한다. 새 대상에서 사용할 키를 다시 입력해야 한다. 단순한 리전 별칭 변경과 Vertex AI의 조회 필터 변경은 키를 유지한다. Kimi·Groq·OpenRouter의 사용자 지정 주소는 HTTPS만 지원하며 URL 안에 로그인 정보, 쿼리, 프래그먼트를 넣을 수 없다.

[코딩 도구의 로컬 사용량 요약](usage-reports.md)에서 지원하는 JSON 형식과 자동 연결 없이 확인할 수 있는 범위를 설명한다.

## 비교 검사

저장소 루트에서 실행한다. 최초 Rust 빌드에는 잠금 파일의 의존성이 필요하다.

```sh
(cd rust && cargo test --locked -p coderim-contracts -p coderim-providers -p coderim-claude-bridge)
node rust/crates/providers/tests/script-reference.mjs
rust/crates/providers/tests/mac-reference.sh
```

1. Rust 검사에서 [합성 전송 계층](src/matrix.rs)은 HTTP를 사용하는 67개 ID의 정상·대체 경로 106건을 Mac과 Windows 프로필로 각각 실행한다. 요청의 주소·메서드와 명시된 본문·헤더를 확인하고 예상한 호출이 모두 소비되어야 통과한다. 각 ID의 첫 사례에는 401·403·429·500, 깨진 본문, 빈 본문, 빈 객체, 취소, 설정 교체를 추가한다. 과금 가능 경로는 동의 철회 후 전송 0건도 확인한다. [루프백 시험](tests/http.rs)에서는 공개 API와 실제 HTTP 클라이언트로 Wayfinder 조회와 응답 도중 취소를 확인한다. 전송 크기와 리디렉션 검사는 [HTTP 모듈](src/http.rs)에도 있다.
2. HTTP를 사용하지 않는 Codex·Claude·JetBrains는 [로컬 검사](tests/account.rs)를 실행한다. Codex는 [가짜 프로세스와 실제 파이프](src/codex.rs)로 JSON-RPC 초기화와 한도 응답을 확인하고 인증·권한·요청 제한 오류를 따로 재생한다. Claude와 JetBrains 파일에는 HTTP 상태가 없다. 두 경로는 파일 없음·손상·오래됨·취소·계정 또는 파일 교체를 확인한다. [Claude 도우미 검사](../../apps/claude-bridge/tests/process.rs)는 임시 홈에서 연결·해제와 사용자 편집 보존도 확인한다.
3. [스크립트 비교](tests/script-reference.mjs)는 Windows에 번들된 16개 스크립트를 기존 실행 환경의 진입점으로 호출한다. [Mac 비교](tests/mac-reference.sh)는 기존 macOS Debug 빌드와 고정된 CodexBar 체크아웃이 필요하다. 임시 홈과 네트워크 차단 환경에서 [기존 Swift 구현 44개](tests/mac-reference.swift)를 실행한 뒤 Mac 스크립트 16개를 대조한다. Mac의 확장 59개는 Swift 44개와 스크립트 15개다. 나머지 스크립트는 기본 어댑터와 연결된 Z.ai의 `glm`이다. 제품 바이너리는 이 비교 도구나 이전 실행 엔진을 링크하지 않는다.
4. 비교 기준은 같은 합성 입력에서 읽은 대표 사용률·금액·개수·상태와 양쪽 모두 명시한 기간이다. Kilo는 선불 잔액 다음의 구독 항목을 비교한다. Gemini CLI는 동일 수치의 합성 CLI 표와 API 응답을 대조한다. Bedrock은 해당 기간의 비용 합계를 대조한다. 비교 결과는 외부 서버나 로그인 흐름의 동작을 보증하지 않는다.

## 서비스별 측정과 보조 경로

서비스 ID는 구현으로, 검사 자료는 합성 응답 또는 로컬 테스트로 연결된다. 표의 입력 이름은 앱에서 전달할 수 있는 설정이다. 일부 항목은 특정 경로나 플랜에서만 필요하다.

### A · 로컬 기록과 계정 한도 2개

| 서비스 ID | 연결 설정 | 측정과 보조 경로 | 검사 자료 |
|---|---|---|---|
| [`codex`](src/codex.rs) | `codex_path` | 공식 앱 또는 선택한 CLI의 `app-server`에 기간별 한도와 크레딧을 요청한다. 여러 한도 중 사용률이 가장 높은 항목을 찾는다. | [codex](src/codex.rs) |
| [`claude`](src/claude.rs) | 없음 | 상태 줄과 SessionStart가 남기는 전용 파일을 읽는다. 연결한 계정과 일치하는 첫 응답까지 대기한다. | [account](tests/account.rs) |

### B · 개발 도구와 로컬 모델 9개

| 서비스 ID | 연결 설정 | 측정과 보조 경로 | 검사 자료 |
|---|---|---|---|
| [`copilot`](src/tools.rs) | `token` · `oauth_client_id` | 프리미엄 요청을 먼저 표시한다. 실제 할당량과 남은 요청을 구분하고 월 경계가 확인되면 해당 월 길이로 계산한다. | [tools](tests/fixtures/tools.json) |
| [`cursor`](src/tools.rs) | `credential` · `quota_file` | Auto의 0과 API 미보고, 개인·팀 지출과 무제한을 구분한다. | [tools](tests/fixtures/tools.json) |
| [`grok`](src/tools.rs) | `token` · `quota_file` | 청구 내역의 크레딧 소진율과 상품별 비율을 구분한다. 주간 한도를 처음 사용하기 전의 0도 표시한다. | [tools](tests/fixtures/tools.json) |
| [`opencode`](src/tools.rs) | `api_key` | OpenCode Go의 5시간·주간·월간 한도를 조회한다. 로컬 토큰 집계는 생성하지 않는다. | [tools](tests/fixtures/tools.json) |
| [`commandcode`](src/tools.rs) | `api_key` · `organization_id` | 현재 조직의 크레딧·구독·사용량 요약으로 월간 한도를 계산한다. | [tools](tests/fixtures/tools.json) |
| [`glm`](src/tools.rs) | `api_key` · `region` · `organization_id` · `project_id` · `quota_file` | 세션·주간·MCP 순서로 정렬한다. 조직·프로젝트 ID는 함께 지정한다. 중국 계정의 CNY 잔액과 모델 사용량도 조회한다. | [tools](tests/fixtures/tools.json) |
| [`ollama`](src/tools.rs) | `api_key` | Cloud의 월간·주간·세션 사용률과 모델별 요청을 읽는다. Mac은 환경 변수, Windows는 저장한 키를 먼저 쓴다. | [tools](tests/fixtures/tools.json) |
| [`gemini`](src/google.rs) | `token` · `project_id` · `oauth_client_id` · `oauth_client_secret` · `quota_file` | Antigravity의 그룹별 한도, 주간 리셋과 모델별 상세를 유지한다. 기본 잔여율만 나오면 사용자 할당량을 조회한다. | [tools](tests/fixtures/tools.json) |
| [`ollama-local`](src/tools.rs) | 없음 | 루프백 /api/ps에서 실행 개수와 모델별 메모리를 구분한다. 같은 이름은 가장 큰 점유량으로 요약한다. Cloud 인증은 보내지 않는다. | [tools](tests/fixtures/tools.json) |

### C · 키·프록시·청구 내역 22개

| 서비스 ID | 연결 설정 | 측정과 보조 경로 | 검사 자료 |
|---|---|---|---|
| [`openai`](src/activity.rs) | `admin_key` · `api_key` · `project_id` · `history_days` | 관리자 키로 조직 비용과 모델별 토큰·요청을 일 단위로 읽는다. 별도 API 키가 있으면 권한 부족 시 크레딧 경로를 시도한다. | [platform](tests/fixtures/platform.json) |
| [`clinepass`](src/quotas.rs) | `api_key` | 구독의 5시간·주간·월간 사용량과 초기화 시각을 읽는다. | [platform](tests/fixtures/platform.json) |
| [`fireworks`](src/billing.rs) | `api_key` · `account_id` | 선택한 계정의 30일 지출을 통화별로 합산한다. 계정이 사라지면 다시 선택해야 한다. | [billing](tests/fixtures/billing.json) |
| [`moonshot`](src/billing.rs) | `api_key` · `region` | 국제(`intl`, USD) 또는 중국(`cn`, CNY) 리전의 가용 잔액을 읽는다. 리전마다 해당 키를 다시 입력한다. | [billing](tests/fixtures/billing.json) |
| [`synthetic`](src/quotas.rs) | `api_key` | 5시간·주간 토큰·시간당 검색을 구분하고 주간 한도에 금액 근거가 있으면 USD도 표시한다. | [platform](tests/fixtures/platform.json) |
| [`openrouter`](src/activity.rs) | `api_key` · `management_key` · `endpoint` | 충전·사용·잔액·키 한도·요청 속도를 구분한다. 관리 키가 있으면 공식 주소 openrouter.ai에서 완료된 30일의 토큰·요청·비용도 읽는다. | [platform](tests/fixtures/platform.json) |
| [`elevenlabs`](src/billing.rs) | `api_key` | 구독의 문자 사용량과 남은 크레딧을 계산한다. | [billing](tests/fixtures/billing.json) |
| [`deepinfra`](src/billing.rs) | `api_key` | 결제 주기 지출·한도, 정지 사유, 잔액·미납액, 월 지출을 분리한다. | [billing](tests/fixtures/billing.json) |
| [`crof`](src/quotas.rs) | `api_key` | 잔여 요청 수와 계정 크레딧을 구분한다. | [platform](tests/fixtures/platform.json) |
| [`venice`](src/quotas.rs) | `api_key` | DIEM 사용량과 USD 잔액을 구분한다. | [platform](tests/fixtures/platform.json) |
| [`llmproxy`](src/proxies.rs) | `api_key` · `endpoint` | 최저 잔여량과 이른 리셋을 찾는다. 요약 수치가 없으면 요청·토큰·비용을 합산하고 요청 상위 3개 공급자를 보여 준다. | [billing](tests/fixtures/billing.json) |
| [`litellm`](src/proxies.rs) | `api_key` · `endpoint` | 가상 키 정보와 허용된 사용자 정보를 결합한다. | [billing](tests/fixtures/billing.json) |
| [`deepgram`](src/quotas.rs) | `api_key` · `project_id` · `endpoint` | 지정한 프로젝트 또는 최대 32개의 프로젝트를 집계한다. 기간과 요청, 입출력, 문자, 오디오·청구·에이전트 시간을 분리한다. | [platform](tests/fixtures/platform.json) |
| [`poe`](src/activity.rs) | `api_key` | 포인트 잔액 및 UTC 오늘·최근 7일·30일 사용량과 비용, 상위 모델·유형과 최신 3건을 보인다. 이력은 최대 5페이지·500건이다. | [platform](tests/fixtures/platform.json) |
| [`chutes`](src/chutes.rs) | `api_key` · `endpoint` | 기간별 구독을 읽고 누락된 항목은 할당량 정의와 항목별 사용량으로 보완한다. | [billing](tests/fixtures/billing.json) |
| [`neuralwatt`](src/billing.rs) | `api_key` | 에너지 할당량과 요금제 금액을 별도로 표시한다. | [billing](tests/fixtures/billing.json) |
| [`clawrouter`](src/quotas.rs) | `api_key` · `endpoint` · `budget` | 월간 원장과 실제 비용을 분리한다. 성공·실패, 입출력 토큰, 실제 비용 순 상위 20개 경로를 표시한다. | [platform](tests/fixtures/platform.json) |
| [`sub2api`](src/quotas.rs) | `api_key` · `endpoint` | 구독과 추가 구간, 잔액, 오늘·전체 요청·토큰·실비를 분리한다. | [platform](tests/fixtures/platform.json) |
| [`zenmux`](src/billing.rs) | `api_key` | 5시간·주간 flow 및 계정 상태를 읽는다. 종량제 잔액 조회가 실패해도 기본 한도를 보존한다. | [billing](tests/fixtures/billing.json) |
| [`aiand`](src/billing.rs) | `api_key` | 최근 30일 요청 로그를 페이지별로 합산한다. 불완전한 합계에는 부분 상태를 붙인다. | [billing](tests/fixtures/billing.json) |
| [`xai`](src/activity.rs) | `api_key` · `team_id` | 선택한 팀의 선불 잔액과 청구 내역을 조회한다. | [platform](tests/fixtures/platform.json) |
| [`ibmbob`](src/billing.rs) | `api_key` · `team_id` | 인스턴스별 팀 사용량을 나누고 모든 팀의 결과가 있을 때 합산한다. 모든 분모가 있고 합이 양수일 때만 합산 비율을 표시한다. | [billing](tests/fixtures/billing.json) |

### D · 편집기와 워크스페이스 12개

| 서비스 ID | 연결 설정 | 측정과 보조 경로 | 검사 자료 |
|---|---|---|---|
| [`opencode-zen`](src/zen.rs) | `credential` · `workspace_id` | Zen 워크스페이스 구독을 조회한다. 종량제에서는 월 지출과 잔액을 조회한다. 응답의 스크립트는 실행하지 않는다. | [editors](tests/fixtures/editors.json) |
| [`gemini-cli`](src/google.rs) | `token` · `project_id` · `oauth_client_id` · `oauth_client_secret` · `quota_file` | Code Assist 프로젝트의 Pro·Flash·Flash Lite 계열별 최저 잔여와 일간 리셋, 모델별 한도를 조회한다. | [tools](tests/fixtures/tools.json) |
| [`kilo`](src/editors.rs) | `token` · `organization_id` | 일괄 요청으로 Kilo Pass 기간별 지출과 크레딧을 구분한다. 구독이 없으면 잔액만 표시한다. | [editors](tests/fixtures/editors.json) |
| [`kiro`](src/editors.rs) | `token` · `region` · `profile_arn` · `quota_file` | 기본·보너스·초과 사용과 요금을 구분한다. 요약 파일에는 만료일과 컨텍스트 구성도 담을 수 있다. | [editors](tests/fixtures/editors.json) |
| [`augment`](src/editors.rs) | `credential` · `quota_file` | Auggie CLI 요약이나 계정 크레딧을 읽는다. 구독만 실패하면 정상 사용량을 유지하고 한도가 없으면 수량만 표시한다. | [editors](tests/fixtures/editors.json) |
| [`jetbrains`](src/jetbrains.rs) | `quota_file` | 지정한 IDE 또는 최신 IDE 옵션 XML의 크레딧을 확인한다. 파일 수정 시각을 측정 시각으로 쓴다. | [jetbrains](tests/fixtures/jetbrains.xml) |
| [`amp`](src/editors.rs) | `token` · `quota_file` | Agent·Other·Orb·무료 한도와 구독 기간, 개인 및 워크스페이스별 잔액을 구분한다. | [editors](tests/fixtures/editors.json) |
| [`warp`](src/editors.rs) | `token` | GraphQL로 사용자 요청 한도와 추가 크레딧을 조회한다. | [editors](tests/fixtures/editors.json) |
| [`windsurf`](src/windsurf.rs) | `token` · `quota_file` | 구독 응답에서 일간·주간 한도를 읽는다. 로컬 경로를 지정하면 해당 Windsurf 플랜 캐시 한 건을 읽는다. 구형 메시지·Flow·Flex 잔여량도 지원한다. | [editors](tests/fixtures/editors.json) |
| [`zed`](src/editors.rs) | `token` · `user_id` | 예측 사용량과 결제 주기 경과·종료를 분리한다. 무제한 항목에 비율을 지정하지 않는다. | [editors](tests/fixtures/editors.json) |
| [`codebuff`](src/editors.rs) | `token` · `include_subscription` | 기본 크레딧·충전 설정·잔액을 구독 주간 한도와 분리한다. 분모가 없으면 사용액만 표시한다. | [editors](tests/fixtures/editors.json) |
| [`wayfinder`](src/editors.rs) | `endpoint` | 로컬 게이트웨이의 최근 30일 요청·토큰·절감액과 상위 5개 경로를 읽는다. 누적 지연 시간의 평균은 별도 항목으로 표시한다. | [editors](tests/fixtures/editors.json) |

### E · 계정과 구독 21개

| 서비스 ID | 연결 설정 | 측정과 보조 경로 | 검사 자료 |
|---|---|---|---|
| [`alibaba`](src/plans.rs) | `api_key` · `region` | 해당 리전의 Coding Plan을 조회한다. 구독만 확인되면 카운터 누락을 표시한다. | [token_plans](tests/fixtures/token_plans.json) |
| [`alibabatokenplan`](src/plans.rs) | `credential` · `region` · `sec_token` · `csrf` · `quota_file` | 국제·중국 리전의 기업용 구독 요약 또는 개인용 사용량·구독·한도 설정을 확인한다. | [token_plans](tests/fixtures/token_plans.json) |
| [`qwencloud`](src/plans.rs) | `credential` · `sec_token` · `csrf` | 개인용 Token Plan의 사용량과 구독·한도 설정을 결합한다. | [token_plans](tests/fixtures/token_plans.json) |
| [`factory`](src/subscriptions.rs) | `api_key` | 계정별 청구 한도를 확인한다. 구형 응답에서는 조직 구독의 토큰 사용량으로 보완한다. | [subscriptions](tests/fixtures/subscriptions.json) |
| [`devin`](src/subscriptions.rs) | `token` · `organization_id` | 선택한 조직의 ID 또는 주소에 맞춰 일간·주간 한도와 지출을 조회한다. | [subscriptions](tests/fixtures/subscriptions.json) |
| [`minimax`](src/subscriptions.rs) | `api_key` · `region` · `quota_file` | 모델별 Coding Plan과 포인트, 청구 내역에 있는 오늘·30일의 토큰·금액·주요 모델을 확인한다. | [subscriptions](tests/fixtures/subscriptions.json) |
| [`manus`](src/accounts.rs) | `credential` | 월간·일간·추가 크레딧의 사용량과 잔량을 구분한다. | [accounts](tests/fixtures/accounts.json) |
| [`kimi`](src/subscriptions.rs) | `api_key` · `endpoint` · `quota_file` | 주간·가변 세션·월 합계를 구분한다. 같은 주간 한도가 반복되면 한 번만 표시한다. | [subscriptions](tests/fixtures/subscriptions.json) |
| [`t3chat`](src/accounts.rs) | `credential` | 현재 구독의 일반 메시지와 추가 한도를 구분한다. | [accounts](tests/fixtures/accounts.json) |
| [`perplexity`](src/accounts.rs) | `credential` | 정기 지급 크레딧과 추가 크레딧을 구분한다. | [accounts](tests/fixtures/accounts.json) |
| [`mimo`](src/allowances.rs) | `credential` · `quota_file` | 월 한도와 현금·증정·총잔액을 분리한다. 로컬 MiMo 요약 JSON을 지정하면 기록 시점의 토큰과 세션만 표시한다. | [allowances](tests/fixtures/allowances.json) |
| [`sakana`](src/statements.rs) | `credential` | 5시간·주간 한도와 플랜 가격을 읽는다. 병행하는 종량제 잔액·기간 지출 조회가 200ms를 넘기면 기본 한도를 남긴다. | [statements](tests/fixtures/statements.json) |
| [`abacus`](src/allowances.rs) | `credential` | 조직 연산 포인트와 청구 요금제를 결합한다. | [allowances](tests/fixtures/allowances.json) |
| [`mistral`](src/statements.rs) | `credential` · `vibe_credential` · `vibe_csrf` | 월별 청구와 잔액을 확인한다. 선택한 별도 콘솔 계정으로 Vibe 한도를 추가할 수 있다. | [statements](tests/fixtures/statements.json) |
| [`deepseek`](src/subscriptions.rs) | `api_key` · `quota_file` · `cost_file` | API 잔액과 충전금·지급금을 통화별로 읽는다. 월간 또는 키별 사용량과 비용 보고서를 선택하면 집계 기간과 모델별 수치를 추가한다. | [subscriptions](tests/fixtures/subscriptions.json) |
| [`qoder`](src/accounts.rs) | `credential` · `region` | 선택한 지역의 모델 크레딧을 조회한다. | [accounts](tests/fixtures/accounts.json) |
| [`stepfun`](src/allowances.rs) | `token` · `device_id` | 승인된 기기와 연결한 Step Plan의 사용 한도와 구독 상태를 함께 조회한다. | [allowances](tests/fixtures/allowances.json) |
| [`groq`](src/subscriptions.rs) | `api_key` · `endpoint` · `quota_file` | 조직 지표에서 분당 요청·토큰·캐시 적중을 읽는다. 콘솔 활동 JSON을 지정하면 기간 비용·토큰과 상위 20개 모델을 추가한다. | [subscriptions](tests/fixtures/subscriptions.json) |
| [`longcat`](src/allowances.rs) | `credential` | 토큰 팩 요약이 없으면 기존 토큰 사용량을 조회한다. 보류 중인 팩은 별도로 확인한다. | [allowances](tests/fixtures/allowances.json) |
| [`zoommate`](src/allowances.rs) | `token` | 무제한·미보고·초과와 일별·30일 크레딧 이력을 분리한다. 이력은 최대 20페이지·1,000건이며 주기와 종료 시각으로 속도를 계산한다. | [allowances](tests/fixtures/allowances.json) |
| [`notion`](src/allowances.rs) | `credential` · `workspace_id` | 계정과 워크스페이스를 확인하고 AI 크레딧을 읽는다. 워크스페이스 미지정 시 기업용을 우선하며 계정이 모호하면 중단한다. | [allowances](tests/fixtures/allowances.json) |

### F · 클라우드 4개

| 서비스 ID | 연결 설정 | 측정과 보조 경로 | 검사 자료 |
|---|---|---|---|
| [`azureopenai`](src/cloud.rs) | `api_key` · `endpoint` · `deployment` · `api_version` | 승인한 Azure 배포에 소량의 모델 요청을 보내고 배포 상태만 표시한다. 모델 호출 비용이 발생할 수 있다. | [cloud](tests/fixtures/cloud.json) |
| [`vertexai`](src/cloud.rs) | `token` · `project_id` · `region` | Cloud Monitoring의 지역·지표·한도별 시계열을 대응시킨다. 여러 상한이 일치하면 임의로 합치지 않는다. | [cloud](tests/fixtures/cloud.json) |
| [`doubao`](src/doubao.rs) | `api_key` · `access_key_id` · `region` | Volcengine Coding Plan과 Agent Plan의 AFP 조회를 분리한다. 유효한 요금제에 맞춰 표시한다. | [cloud](tests/fixtures/cloud.json) |
| [`bedrock`](src/bedrock.rs) | `api_key` · `access_key_id` · `session_token` · `region` · `budget` | Cost Explorer의 이달 합계와 선택한 USD 예산을 비교한다. 청구 통화가 다르면 비용만 표시한다. CloudWatch의 최근 14일 Claude 사용량이 누락되면 부분 표시한다. | [cloud](tests/fixtures/cloud.json) |

## 남은 환경 확인

[서비스 대장](../../../Documentation/RustRewrite/coverage.md#providers)에서 OS별 실제 연결과 권한을 별도로 판정한다. 합성 시험은 macOS 호스트에서 수행했다. 실계정과 유료 요청은 사용하지 않았다. Windows 프로필 결과와 교차 컴파일은 Windows에서 네이티브로 실행한 증거에 포함하지 않는다.

- 이전 버전의 로그인 방식과 차이가 있다. 이 수집기는 사용자가 승인한 키·토큰·계정별 연결 설정을 입력받는다. 브라우저, 에디터의 로컬 로그인 저장소, 서비스 계정 JSON에서 인증 정보를 자동으로 수집하지 않는다. 인증 갱신은 해당 서비스의 승인된 경로가 필요하다.
- Antigravity는 Google 프로젝트 기반 조회를 쓴다. 제어 중인 언어 서버를 탐색하지 않는다. Vertex AI는 프로젝트와 액세스 토큰을 받는다. Groq는 조직 지표, DeepSeek는 API 잔액으로 범위를 한정한다. 웹 콘솔, 일부 조직 요금제, 지역별 대체 경로는 독립 확인이 필요하다.
- 실기 검사는 별도 시험 계정을 선택하고 연결 방법·지역·요금제를 기록한 뒤 측정 시각, 단위, 초기화 시각을 해당 서비스의 표시와 대조한다. 계정 교체와 권한 철회 후 이전 값이 다시 게시되지 않는지도 확인한다. 과금 가능 경로는 개별 동의가 있는 환경에서만 실행한다. 기록에는 인증 값과 원문 응답을 남기지 않는다.

[서비스 36–70 확인 기록](provider-checks-36-70.md)에 연결 경로와 대조한 응답, 확인할 수 없었던 범위를 정리했다.
