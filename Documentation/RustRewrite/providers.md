# 제공업체 70개 검토표

[검토 안내](README.md) · [공통 연결 기능 P01–P09](features.md#providers) · [구조](architecture.md)

기준은 `6ae4bb71`이다. **ID**는 CLI·위젯·저장 설정의 기준이다. **결정** 칸에 유지·개선·제거·보류 중 하나를 적는다. 서비스는 유지하고 특정 로그인 방식만 빼려면 메모에 플랫폼과 연결 방법을 적는다. 서비스 이름을 누르면 연결 안내가 열린다.

- **Mac**은 [등록 코드](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Notch/NotchController.swift)에 따라 그룹을 나눴다. 연결 열에는 [기존 가이드](../../docs/ko/providers.md)의 대표 경로를 요약했다. 플랜, 권한, OS에 따라 대체 경로가 다르다.
- **Win JS**의 ●는 [Windows의 번들 스크립트 목록](../../Windows/src/CodeRim.Core/Providers/ScriptProviders.cs)에 있는 16개 ID다. 빈칸은 그 목록 밖이라는 뜻이다. [Windows 카탈로그](../../Windows/src/CodeRim.Core/Resources/providers.json)에도 70개 ID가 모두 존재한다. 실계정 연결 성공 여부는 별도 검증이 필요하다.
- **ID 주의**  `gemini`는 Antigravity, `gemini-cli`는 Gemini CLI다. `opencode`는 Go, `opencode-zen`은 Zen이다. `glm`은 상류의 `zai`와 연결된다. [ID 변환](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Providers/ExtendedProviderCatalog.swift) · [CLI·위젯 ID](../../Sources/CodeRimShared/CompanionProviderID.swift)
- **변경 영향**  한 서비스를 제외할 때는 기존 선택·캐시, CLI 인수, 위젯 선택, 모바일 필터, 로고, 웹 목록과 가이드를 함께 확인한다. 로컬 기록이 있는 두 서비스는 DB와 저장 계정 처리도 결정해야 한다.

## 전용 수집과 한도 연동 · 2개

두 서비스만 로컬 토큰 DB, 저장 계정 전환, 세션 단위 분석을 제공한다.

| ID | 서비스 | 대표 연결 경로 | 표시 내용 | Win JS | 결정 | 메모 |
|---|---|---|---|:---:|---|---|
| `codex` | [Codex](../../docs/ko/providers/codex.md) | 공식 앱·CLI, 로컬 기록 | 계정 사용 한도와 로컬 토큰 사용 기록 |  | — | |
| `claude` | [Claude Code](../../docs/ko/providers/claude.md) | 공식 CLI, 상태 줄, 로컬 기록 | 로컬 토큰 사용 기록과 상태 표시줄을 통한 사용 한도 |  | — | |

## 기본 어댑터와 대체 경로 · 8개

[HybridNotchProvider](https://github.com/dlfkdLR/CodeRim/blob/v2.1.41/Sources/CodeRim/Providers/HybridNotchProvider.swift)가 기존 도구의 연결과 CodexBar 조회를 연결한다. OpenCode Go는 Mac 활동 감시도 포함한다.

| ID | 서비스 | 대표 연결 경로 | 표시 내용 | Win JS | 결정 | 메모 |
|---|---|---|---|:---:|---|---|
| `copilot` | [GitHub Copilot](../../docs/ko/providers/copilot.md) | GitHub CLI·기기 로그인 | GitHub CLI 로그인 정보를 통해 확인하는 Copilot 할당량 |  | — | |
| `cursor` | [Cursor](../../docs/ko/providers/cursor.md) | Cursor 앱·Agent | 에디터 또는 Cursor Agent에서 가져오는 요금제 사용량 |  | — | |
| `grok` | [Grok](../../docs/ko/providers/grok.md) | Grok CLI | Grok CLI를 통해 확인하는 크레딧과 사용량 |  | — | |
| `opencode` | [OpenCode Go](../../docs/ko/providers/opencode.md) | OpenCode Go 로그인·구독 | OpenCode 로그인 정보를 통해 확인하는 Go 요금제 사용량 |  | — | |
| `commandcode` | [Command Code](../../docs/ko/providers/commandcode.md) | Command Code 로그인 | 계정 크레딧 사용량 |  | — | |
| `glm` | [GLM (Z.ai / z.ai)](../../docs/ko/providers/glm.md) | 지원 도구의 GLM Coding Plan 키 | Z.ai Coding Plan 사용량 | ● | — | |
| `ollama` | [Ollama Cloud](../../docs/ko/providers/ollama.md) | API 키 | API 키를 통해 확인하는 클라우드 사용량 |  | — | |
| `gemini` | [Antigravity](../../docs/ko/providers/gemini.md) | 실행 중인 로컬 언어 서버 | 로컬 언어 서버에서 가져오는 모델별 허용 사용량 |  | — | |

## 로컬 런타임 · 1개

로컬 모델과 메모리를 보여 준다. 클라우드 계정 한도와 별개다.

| ID | 서비스 | 대표 연결 경로 | 표시 내용 | Win JS | 결정 | 메모 |
|---|---|---|---|:---:|---|---|
| `ollama-local` | [Ollama Local](../../docs/ko/providers/ollama-local.md) | 로컬 Ollama 런타임 | 로드된 모델과 로컬 메모리 사용량 |  | — | |

## CodexBar 확장 · 59개

고정된 CodexBarCore의 등록 정보를 읽는다. xAI와 Poe는 [공유 스크립트](../../Sources/CodeRim/Resources/ProviderScripts/)도 사용한다.

| ID | 서비스 | 대표 연결 경로 | 표시 내용 | Win JS | 결정 | 메모 |
|---|---|---|---|:---:|---|---|
| `abacus` | [Abacus AI](../../docs/ko/providers/abacus.md) | 웹 세션 | ChatLLM 및 RouteLLM 연산 크레딧 |  | — | |
| `aiand` | [ai&](../../docs/ko/providers/aiand.md) | 요청 로그 조회 키 | 최근 30일간 지출 |  | — | |
| `alibaba` | [Alibaba (Alibaba Coding Plan)](../../docs/ko/providers/alibaba.md) | 웹 세션·지역별 키 | Alibaba Coding Plan 할당량 |  | — | |
| `alibabatokenplan` | [Alibaba Token Plan](../../docs/ko/providers/alibabatokenplan.md) | Bailian CLI·웹 세션 | Bailian 토큰 요금제 사용량 |  | — | |
| `amp` | [Amp](../../docs/ko/providers/amp.md) | CLI·API 토큰·웹 세션 | CLI 사용량과 계정 크레딧 |  | — | |
| `augment` | [Augment](../../docs/ko/providers/augment.md) | CLI·웹 세션 | 계정 크레딧 |  | — | |
| `bedrock` | [AWS Bedrock](../../docs/ko/providers/bedrock.md) | AWS 프로필·리전, 과금 가능 | AWS 지출과 예산 |  | — | |
| `azureopenai` | [Azure OpenAI](../../docs/ko/providers/azureopenai.md) | 배포 정보·키, 과금 가능 | 계정 할당량이 아닌 엔드포인트 및 배포 상태 확인 |  | — | |
| `chutes` | [Chutes](../../docs/ko/providers/chutes.md) | 구독 API 키 | 구독 사용량과 기간별 할당량 |  | — | |
| `clawrouter` | [ClawRouter](../../docs/ko/providers/clawrouter.md) | 라우터 키·URL | 라우터 지출과 월간 예산 | ● | — | |
| `clinepass` | [ClinePass](../../docs/ko/providers/clinepass.md) | 구독 API 키 | 5시간, 주간, 월간 사용 한도 | ● | — | |
| `codebuff` | [Codebuff](../../docs/ko/providers/codebuff.md) | API 토큰·CLI | 크레딧과 주간 사용 한도 |  | — | |
| `crof` | [Crof](../../docs/ko/providers/crof.md) | API 키 | 크레딧 잔액과 사용 가능한 요청 할당량 | ● | — | |
| `deepgram` | [Deepgram](../../docs/ko/providers/deepgram.md) | API 키·프로젝트 | 음성 및 API 사용량 지표 | ● | — | |
| `deepinfra` | [DeepInfra](../../docs/ko/providers/deepinfra.md) | 청구 조회 키 | 잔액, 지출, 설정된 한도 |  | — | |
| `deepseek` | [DeepSeek](../../docs/ko/providers/deepseek.md) | API 키·추가 플랫폼 세션 | API 크레딧 잔액 |  | — | |
| `devin` | [Devin](../../docs/ko/providers/devin.md) | 웹 세션·계정 토큰 | 계정의 기간별 할당량 |  | — | |
| `doubao` | [Doubao](../../docs/ko/providers/doubao.md) | arkcli·Ark 키, 과금 가능 | Ark 요금제 사용량과 요청 한도 확인 |  | — | |
| `factory` | [Droid (Factory)](../../docs/ko/providers/factory.md) | API 키·웹 세션 | Factory 사용량 및 청구 정보 |  | — | |
| `elevenlabs` | [ElevenLabs](../../docs/ko/providers/elevenlabs.md) | 구독 API 키 | 구독 크레딧과 사용량 |  | — | |
| `fireworks` | [Fireworks](../../docs/ko/providers/fireworks.md) | API 키·계정 식별자 | 최근 30일간 계정 지출 |  | — | |
| `gemini-cli` | [Gemini (Gemini CLI)](../../docs/ko/providers/gemini-cli.md) | Gemini CLI 로그인 | Gemini CLI 인증 정보를 통해 확인하는 할당량 |  | — | |
| `groq` | [Groq (GroqCloud)](../../docs/ko/providers/groq.md) | 콘솔 세션·기업 지표 키 | 콘솔 사용량과 지출 |  | — | |
| `ibmbob` | [IBM Bob](../../docs/ko/providers/ibmbob.md) | 구독 팀 API 키 | Bobcoin 사용량 |  | — | |
| `jetbrains` | [JetBrains AI](../../docs/ko/providers/jetbrains.md) | IDE의 로컬 한도 파일 | 설치된 JetBrains IDE에서 확인할 수 있는 할당량 정보 |  | — | |
| `kilo` | [Kilo](../../docs/ko/providers/kilo.md) | API 토큰·CLI 로그인 | Kilo Pass 사용량 |  | — | |
| `kimi` | [Kimi Code (Kimi)](../../docs/ko/providers/kimi.md) | Kimi Code 키·세션 | Kimi Code 할당량과 요청 빈도 제한 |  | — | |
| `kiro` | [Kiro](../../docs/ko/providers/kiro.md) | Kiro CLI | CLI 사용량과 월간 크레딧 |  | — | |
| `litellm` | [LiteLLM](../../docs/ko/providers/litellm.md) | 가상 키·프록시 URL | 키별 및 팀별 지출 예산 |  | — | |
| `llmproxy` | [LLM Proxy](../../docs/ko/providers/llmproxy.md) | 프록시 키·URL | 프록시 할당량과 사용량 |  | — | |
| `longcat` | [LongCat](../../docs/ko/providers/longcat.md) | 수동 웹 세션 | 계정의 기간별 할당량 |  | — | |
| `manus` | [Manus](../../docs/ko/providers/manus.md) | 웹 세션 | 크레딧 잔액과 일일 허용 사용량 | ● | — | |
| `minimax` | [MiniMax](../../docs/ko/providers/minimax.md) | Coding Plan 키·웹 세션 | Coding Plan 사용량 |  | — | |
| `mistral` | [Mistral](../../docs/ko/providers/mistral.md) | 웹 세션 | API 지출과 요금제 사용 한도 |  | — | |
| `moonshot` | [Moonshot / Kimi Open Platform (Kimi API)](../../docs/ko/providers/moonshot.md) | 지역별 API 키 | Kimi Open Platform API 잔액 |  | — | |
| `neuralwatt` | [Neuralwatt](../../docs/ko/providers/neuralwatt.md) | API 키 | API 할당량 사용 현황 |  | — | |
| `notion` | [Notion AI](../../docs/ko/providers/notion.md) | Notion 세션 | AI 허용 사용량 |  | — | |
| `openai` | [OpenAI](../../docs/ko/providers/openai.md) | 조직 관리자 키·일부 잔액 API 키 | API 사용량, 지출, 사용 가능한 크레딧 | ● | — | |
| `opencode-zen` | [OpenCode (OpenCode Zen)](../../docs/ko/providers/opencode-zen.md) | 워크스페이스 웹 세션 | Zen 워크스페이스 구독 사용량 |  | — | |
| `openrouter` | [OpenRouter](../../docs/ko/providers/openrouter.md) | API 키·선택적 관리 키 | 크레딧 잔액과 지출 | ● | — | |
| `perplexity` | [Perplexity](../../docs/ko/providers/perplexity.md) | 웹 세션·수동 세션 | 계정 사용 크레딧 | ● | — | |
| `poe` | [Poe](../../docs/ko/providers/poe.md) | API 키 | 포인트 잔액과 사용 기록 | ● | — | |
| `qoder` | [Qoder](../../docs/ko/providers/qoder.md) | 지역별 웹 세션 | 모델 크레딧 사용량 | ● | — | |
| `qwencloud` | [Qwen Cloud](../../docs/ko/providers/qwencloud.md) | 개인 플랜 웹 세션 | Individual Token Plan 사용 한도 |  | — | |
| `sakana` | [Sakana AI](../../docs/ko/providers/sakana.md) | 수동 웹 세션 | 기간별 할당량과 사용 가능한 크레딧 |  | — | |
| `stepfun` | [StepFun](../../docs/ko/providers/stepfun.md) | 계정 로그인·Oasis-Token | Step Plan 사용 한도 |  | — | |
| `sub2api` | [sub2api](../../docs/ko/providers/sub2api.md) | 그룹 키·게이트웨이 URL | 게이트웨이 할당량과 지갑 잔액 | ● | — | |
| `synthetic` | [Synthetic](../../docs/ko/providers/synthetic.md) | API 키 | API의 기간별 할당량 | ● | — | |
| `t3chat` | [T3 Chat](../../docs/ko/providers/t3chat.md) | 웹 세션 | 채팅 허용 사용량 | ● | — | |
| `venice` | [Venice](../../docs/ko/providers/venice.md) | API 키 | DIEM 및 USD 잔액 | ● | — | |
| `vertexai` | [Vertex AI](../../docs/ko/providers/vertexai.md) | Google Cloud 프로젝트 권한 | Google Cloud 할당량 사용 현황 |  | — | |
| `warp` | [Warp](../../docs/ko/providers/warp.md) | API 토큰 | 요청 한도와 크레딧 |  | — | |
| `wayfinder` | [Wayfinder](../../docs/ko/providers/wayfinder.md) | 로컬 게이트웨이 | 로컬 게이트웨이 상태와 경로 통계 |  | — | |
| `windsurf` | [Windsurf](../../docs/ko/providers/windsurf.md) | 편집기 세션·웹 세션 | 에디터 또는 브라우저 세션에서 가져오는 요금제 사용량 |  | — | |
| `xai` | [xAI](../../docs/ko/providers/xai.md) | 관리 키·팀 | 팀 잔액과 API 지출 | ● | — | |
| `mimo` | [Xiaomi MiMo](../../docs/ko/providers/mimo.md) | 웹 세션 | 계정 잔액과 토큰 요금제 사용량 |  | — | |
| `zed` | [Zed](../../docs/ko/providers/zed.md) | 편집기 로그인 | 에디터 요금제와 허용 사용량 |  | — | |
| `zenmux` | [ZenMux](../../docs/ko/providers/zenmux.md) | 관리 API 키 | 기간별 할당량과 선불 잔액 |  | — | |
| `zoommate` | [ZoomMate](../../docs/ko/providers/zoommate.md) | 웹 세션 | 크레딧 사용량 |  | — | |
