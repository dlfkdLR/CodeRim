# 구현 및 검증 대장

[진행 현황](status.md) · [단계별 조건](acceptance.md) · [작업 순서](plan.md) · [증거 기록](execution.md#evidence)

유형별로 따로 집계한다. 기능 74개, 서비스 70개, 제안 15건은 서로 겹치는 범위다. 같은 작업을 합산해 진행률로 표시하지 않는다. 단계 번호는 M0–M9이며 M01 같은 두 자리 번호는 모바일 기능 ID다.

- **상태**  `—` 미착수, `진행` 작업 중, `검증` 구현 후 검사 중, `통과` 근거 확인, `실패` 재작업, `대기` 외부 조건 미충족. 칸을 비우거나 미실행을 통과로 바꾸지 않는다.
- **구현**  실제 실행 경로와 해당 합성·통합 검사가 통과해야 한다. R4는 기존 선택 복원 검증 결과에 따라 기존 4종 유지도 허용한다.
- **환경**  기능과 제안은 해당하는 모든 플랫폼을 확인한다. 서비스 표는 OS별로 `네이티브 / 실환경` 두 결과를 기록한다. 일부 연결 방식만 확인했으면 남은 경로를 증거에 남기고 통과를 보류한다. 원래 지원하지 않은 세부 경로는 근거가 있을 때만 범위 밖으로 구분한다.
- **증거**  담당자는 단계별 보고서의 해당 항목으로 연결한다. 같은 테스트가 여러 행을 다루면 각 행에서 동일한 증거를 참조할 수 있다.

<a id="features"></a>
## 기존 기능 74개

[상세 동작](features.md) · [단계 배정](plan.md#coverage)

| ID | 기능 | 범위 | 단계 | 구현 | 환경 | 증거 |
|---|---|---|---|---|---|---|
| UI01 | 상주 앱 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| UI02 | 설정 탐색 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| UI03 | 로그인 시 실행 | 양쪽 | M8 | 통과 | 대기 | [M8](evidence/M8.md) |
| UI04 | 새로고침 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| UI05 | 숫자와 달력 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| UI06 | 접근성과 외관 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| UI07 | 앱 정보 | 양쪽 | M8 | 통과 | 대기 | [M8](evidence/M8.md) |
| N01 | 펼침과 숨김 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| N02 | 위치와 크기 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| N03 | 위치 조절 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| N04 | 서비스별 링 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| N05 | 링 외관 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| N06 | 수치 표시 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| N07 | 빠른 조작 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| N08 | 한도 알림 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| N09 | 작업 종료 알림 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| S01 | Codex 활동 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| S02 | Claude 활동 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| S03 | OpenCode 활동 | Mac | M6 | 통과 | 대기 | [M4](evidence/M4.md) |
| S04 | 세션 계층 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| S05 | 추가 상태 표시 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| S06 | 세션으로 이동 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| S07 | 원격·보관 목록 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| P01 | 검색·추가 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| P02 | 로그인 재사용 | 양쪽 | M6 | 통과 | 대기 | [M6](evidence/M6.md) |
| P03 | 수동 설정 | 양쪽 | M6 | 통과 | 대기 | [M6](evidence/M6.md) |
| P04 | 모니터링 해제 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| P05 | Codex 한도 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| P06 | Claude 한도 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| P07 | 단위와 상태 | 양쪽 | M4 | 통과 | 대기 | [M6](evidence/M6.md) |
| P08 | 마지막 확인값 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| P09 | 한도 외 정보 | 양쪽 | M6 | 통과 | 대기 | [M6](evidence/M6.md) |
| A01 | 계정 보관 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| A02 | Codex 수동 전환 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| A03 | Claude 수동 전환 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| A04 | 전환 후 표시 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| A05 | ChatGPT 계정 이력 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| U01 | 로컬 기록 수집 | 양쪽 | M2 | 통과 | 대기 | [M2](evidence/M2.md) |
| U02 | Overview | 양쪽 | M4 | 통과 | 대기 | [M5](evidence/M5.md) |
| U03 | 기간과 구간 선택 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| U04 | 토큰 구성 | 양쪽 | M2 | 통과 | 대기 | [M2](evidence/M2.md) |
| U05 | 모델 분석 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| U06 | 프로젝트 분석 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| U07 | 세션 분석 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| U08 | 전체 채팅 검색 | Mac | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| U09 | 작업 유형 분석 | Mac | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| U10 | API 환산 비용 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| U11 | 이미지 메타데이터 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| U12 | 상세 표시 선택 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| U13 | 데이터 상태 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| U14 | 재집계 | 양쪽 | M5 | 통과 | 대기 | [M2](evidence/M2.md) |
| U15 | 로컬 기록 지우기 | 양쪽 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| C01 | CLI 설치 | 양쪽 | M8 | 통과 | 대기 | [M8](evidence/M8.md) |
| C02 | 사용량 조회 | 양쪽 | M3 | 통과 | 대기 | [M3](evidence/M3.md) |
| C03 | 스크립트 연동 | 양쪽 | M3 | 통과 | 대기 | [M3](evidence/M3.md) |
| C04 | 터미널 표시 | Mac | M3 | 통과 | 통과 | [M3](evidence/M3.md) |
| C05 | Claude CLI 연동 | Win | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| W01 | Usage 위젯 | Mac | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| W02 | History 위젯 | Mac | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| W03 | Metric 위젯 | Mac | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| W04 | Overview 위젯 | Mac | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| W05 | 위젯별 설정과 갱신 | Mac | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| M01 | 페어링 | 양쪽·iOS | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| M02 | 기기별 공유 | 양쪽 | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| M03 | 대시보드 | iOS | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| M04 | Live Activity | iOS | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| M05 | 연결 해제와 삭제 | 양쪽·iOS | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| M06 | 동기화와 부하 관리 | 릴레이 | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| D01 | 진단 | 양쪽 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| D02 | Mac 설치·갱신 | Mac | M8 | 통과 | 대기 | [M8](evidence/M8.md) |
| D03 | Windows 설치·갱신 | Win | M8 | 통과 | 대기 | [M8](evidence/M8.md) |
| D04 | 구버전 이전 | 양쪽 | M8 | 통과 | 대기 | [M8](evidence/M8.md) |
| D05 | 제품 웹사이트 | 웹 | M8 | 통과 | 통과 | [M8](evidence/M8.md) |
| D06 | 문서와 리소스 | 공통 | M8 | 통과 | 대기 | [M8](evidence/M8.md) |

<a id="providers"></a>
## 제공업체 70개

[서비스별 현재 방식](providers.md) · [A–F 이식 순서](plan.md#providers)

| ID | 서비스 | 묶음 | 구현 | Mac 네이티브 / 실환경 | Win 네이티브 / 실환경 | 증거 |
|---|---|---|---|---|---|---|
| `codex` | Codex | A | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `claude` | Claude Code | A | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `copilot` | GitHub Copilot | B | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `cursor` | Cursor | B | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `grok` | Grok | B | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `opencode` | OpenCode Go | B | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `commandcode` | Command Code | B | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `glm` | GLM (Z.ai / z.ai) | B | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `ollama` | Ollama Cloud | B | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `gemini` | Antigravity | B | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `ollama-local` | Ollama Local | B | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `aiand` | ai& | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `chutes` | Chutes | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `clawrouter` | ClawRouter | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `clinepass` | ClinePass | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `crof` | Crof | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `deepgram` | Deepgram | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `deepinfra` | DeepInfra | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `elevenlabs` | ElevenLabs | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `fireworks` | Fireworks | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `ibmbob` | IBM Bob | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `litellm` | LiteLLM | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `llmproxy` | LLM Proxy | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `moonshot` | Moonshot / Kimi Open Platform (Kimi API) | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `neuralwatt` | Neuralwatt | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `openai` | OpenAI | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `openrouter` | OpenRouter | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `poe` | Poe | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `sub2api` | sub2api | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `synthetic` | Synthetic | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `venice` | Venice | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `xai` | xAI | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `zenmux` | ZenMux | C | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `amp` | Amp | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `augment` | Augment | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `codebuff` | Codebuff | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `gemini-cli` | Gemini (Gemini CLI) | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `jetbrains` | JetBrains AI | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `kilo` | Kilo | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `kiro` | Kiro | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `opencode-zen` | OpenCode (OpenCode Zen) | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `warp` | Warp | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `wayfinder` | Wayfinder | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `windsurf` | Windsurf | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `zed` | Zed | D | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `abacus` | Abacus AI | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `alibaba` | Alibaba (Alibaba Coding Plan) | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `alibabatokenplan` | Alibaba Token Plan | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `deepseek` | DeepSeek | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `devin` | Devin | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `factory` | Droid (Factory) | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `groq` | Groq (GroqCloud) | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `kimi` | Kimi Code (Kimi) | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `longcat` | LongCat | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `manus` | Manus | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `minimax` | MiniMax | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `mistral` | Mistral | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `notion` | Notion AI | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `perplexity` | Perplexity | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `qoder` | Qoder | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `qwencloud` | Qwen Cloud | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `sakana` | Sakana AI | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `stepfun` | StepFun | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `t3chat` | T3 Chat | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `mimo` | Xiaomi MiMo | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `zoommate` | ZoomMate | E | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `bedrock` | AWS Bedrock | F | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `azureopenai` | Azure OpenAI | F | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `doubao` | Doubao | F | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |
| `vertexai` | Vertex AI | F | 통과 | 통과 / 대기 | 대기 / 대기 | [M6](evidence/M6.md) |

<a id="changes"></a>
## 개선 6건, 제거·통합 4건, 신규 5건

[제안 근거](recommendations.md) · [제안별 기대 결과](plan.md#recommendations)

| ID | 변경 | 단계 | 구현 | 환경 | 증거 |
|---|---|---|---|---|---|
| I1 | 표시와 알림 분리 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| I2 | 출처·시각 표시 | M3–4 | 통과 | 대기 | [M4](evidence/M4.md) |
| I3 | 실패별 복구 | M4·6 | 통과 | 대기 | [M4](evidence/M4.md) |
| I4 | 사용 속도 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| I5 | 계정 전환 안내 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| I6 | 분석 정합성 | M5 | 통과 | 대기 | [M5](evidence/M5.md) |
| R1 | 중복 알림 제거 | M4 | 통과 | 대기 | [M4](evidence/M4.md) |
| R2 | Ollama 설정 이동 | M4·6 | 통과 | 대기 | [M4](evidence/M4.md) |
| R3 | 구형 팝오버 제외 | M1·4 | 통과 | 대기 | [M4](evidence/M4.md) |
| R4 | 위젯 선택 통합 | M7 | 통과 | 대기 | [M7](evidence/M7.md) |
| F1 | 이전 미리보기 | M3·8 | 통과 | 대기 | [M8](evidence/M8.md) |
| F2 | 이름 가리기 제거 | M5 | 통과 | 대기 | [M5](evidence/M5.md) · [전환 검사](../../rust/apps/desktop/src/engine/tests.rs) |
| F3 | 회복 알림 | M9 | 통과 | 대기 | [M9](evidence/M9.md) |
| F4 | 직전 기간 비교 | M9 | 통과 | 대기 | [M9](evidence/M9.md) |
| F5 | 로컬 진단 | M9 | 통과 | 대기 | [M9](evidence/M9.md) |
