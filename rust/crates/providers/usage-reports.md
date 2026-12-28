# 코딩 도구의 로컬 사용량 요약

[서비스 연결 설정](README.md) · [복원 기준 01–35](../../../Documentation/RustRewrite/macOS-restoration/providers.md) · [읽기 구현](src/reports/tools.rs) · [합성 응답 검사](src/matrix/restoration.rs)

## 보고서 선택과 해제

제공업체 설정에서 아래 서비스의 **한도 파일 경로**(`quota_file`)에 해당 계정의 사용량만 담긴 JSON 파일을 지정한다. 이 11개 서비스에서는 보고서를 선택한 동안 저장한 키가 있어도 네트워크 조회를 하지 않는다. 일반 연결로 돌아가려면 파일 경로를 해제하고 해당 서비스의 연결 설정을 확인한다.

- 절대 경로와 확장자 `.json`을 사용한다. 최대 크기는 8 MiB다. 일반 파일만 읽고 읽는 중 교체된 파일은 다음 갱신에서 다시 확인한다. 선택한 파일의 내용은 변경하지 않는다.
- 마지막 수정 시각을 표시한다. 현재보다 60초 넘게 앞서 있으면 거부한다. 측정 후 5분이 넘었거나 하나 이상의 리셋 시각이 지났으면 오래된 결과로 표시한다.
- **인증 정보, 세션, 계정 설정, 전체 터미널 로그를 넣지 않는다.** 아래 예시는 사용량 필드만 포함한 입력 형식이다. 각 도구의 공식 내보내기 명령이나 자동 로그인 지원을 의미하지 않는다. 파일 자체도 사용자 계정 전용 위치에 보관한다.
- 다른 형식의 예시는 [HTTP 합성 응답](tests/fixtures)에서 각 서비스의 `calls[].body`를 참고한다. 요청 주소·헤더·설정은 보고서에 넣지 않는다.

## 지원 입력

| 서비스 | 최소 예시 | 확인할 내용 |
|---|---|---|
| Cursor | `{"individualUsage":{"plan":{"autoPercentUsed":0}}}` | Auto의 0은 집계한다. API가 미보고일 때는 빈 행을 넣지 않는다. 지표가 없고 `isUnlimited`가 참이면 무제한이다. |
| Grok | `{"config":{"creditUsagePercent":35}}` | 크레딧 소진율이 없을 때 `productUsage`를 쓴다. |
| GLM | `{"data":{"limits":[{"type":"TOKENS_LIMIT","unit":3,"number":5,"percentage":12}]}}` | 세션·주간·MCP 순서로 정렬한다. |
| Antigravity | `{"response":{"groups":[{"displayName":"Plan","buckets":[{"bucketId":"total","displayName":"Shared Remaining","remainingFraction":0.3,"window":"weekly"}]}]}}` | 그룹별 잔여율과 모델별 `models` 또는 `buckets`를 읽는다. `weekly` 표시가 있을 때만 주간으로 분류한다. |
| Gemini CLI | `{"buckets":[{"modelId":"gemini-pro","remainingFraction":0.75}]}` | Pro·Flash·Flash Lite의 모델별 일간 한도와 계열별 최소 잔여를 구분한다. API 키와 Vertex AI는 별도 한도다. |
| Alibaba Token Plan | `{"usage":{"per5HourPercentage":0.25,"per1WeekPercentage":0.4}}` | 개인은 `subscription`·`quotaConfig` 추가 가능. 팀은 `data.EquityList`의 `TotalValue`·`TotalSurplusValue`를 확인한다. |
| Kimi Code | `{"usages":{"limit_7d":{"used_ratio":0.22},"limit_5h":{"used_ratio":0.1}}}` | `FEATURE_CODING`의 가변 구간, `subscriptionBalance`의 월 전체, `ratelimitCode7d`의 별도 Code 주간도 지원한다. |
| Augment | `{"usage":"319,054 credits remaining\n450,000 credits / month"}` | Auggie 표시 문구 또는 `credits`와 `subscription` 응답을 쓴다. 상한을 알 수 없으면 수량만 표시한다. |
| Amp | `{"displayText":"Amp Free: $5 / $10 remaining\nWorkspace Test: $3 remaining"}` | Agent·Other·Orb·무료 사용량과 워크스페이스별 잔액을 구분한다. 구독 기간이 명시된 경우 남은 일수보다 우선한다. |
| Kiro | `{"usage":"Credits (12 of 50 covered in plan)","context":"Context window: 7.5% used (estimated)"}` | 사용량 화면의 텍스트나 `usageBreakdownList`를 읽는다. 컨텍스트 비율은 한도 경고에 사용하지 않는다. [요금제 관리](https://app.kiro.dev/account/usage) |
| MiniMax | `{"data":{"points_balance":300}}` | `model_remains` 또는 `services`와 함께 선택적으로 `billing.charge_records`를 담을 수 있다. |

## MiniMax 청구 내역

파일 측정일 기준 현지 날짜로 오늘과 최근 30일을 집계한다. 아래는 필드 형태를 보여 주는 예시다. 측정일로부터 30일보다 오래된 기록은 합계에서 빠진다.

```json
{
  "data": {
    "points_balance": 300,
    "billing": {
      "total_cnt": 1,
      "charge_records": [
        {
          "created_at": 1768478400,
          "result": "SUCCESS",
          "model": "M3",
          "method": "messages",
          "consume_token": 300,
          "consume_cash_after_voucher": 0.25,
          "currency": "USD"
        }
      ]
    }
  }
}
```

금액은 USD·CNY를 섞지 않는다. 통화가 없으면 단위를 추정하지 않는다. 실패한 호출은 제외하고, 청구 기록 일부가 없거나 날짜를 해석할 수 없으면 부분 결과로 남긴다. 요금제 한도나 포인트에서 현금 비용을 역산하지 않는다.

## 비교 검사와 남은 확인 사항

| 범위 | 자동 검사에서 확인한 내용 | 계정 또는 별도 권한이 필요한 부분 |
|---|---|---|
| 01–03 | [Codex](src/codex.rs)의 Pro 예외와 초기화 크레딧, [Claude](src/claude.rs)의 15분·리셋 경계, Copilot의 28~31일 월간 속도 | 실제 계정의 새 로그인과 기기 코드 승인은 시험하지 않았다. Copilot 기기 코드는 등록한 OAuth 클라이언트가 필요하다. |
| 04–11 | Cursor 무제한과 0, Grok 상품별 대체값, Go·Zen 분리, Command Code 잔액, GLM 순서, Ollama 주간 0과 로컬 중복 모델, Antigravity 그룹 및 모델 | Cursor 설치 앱·브라우저 및 Grok CLI 계정의 로그인 정보를 복사하지 않는다. 그룹 한도는 연결한 경로가 그룹을 제공하거나 사용자 지정 파일에 담긴 경우만 읽는다. |
| 12–20 | OpenAI 프로젝트 범위, Azure 전송 차단, ClinePass 중복, Alibaba 팀·개인, Qwen 보조 실패, Droid 구형 토큰, Fireworks 통화 분리 | 배포 확인은 요청마다 동의해야 한다. 시험은 합성 응답만 사용했다. Token Plan의 CLI 자격 증명 자동 이전은 지원하지 않는다. Fireworks의 404 응답은 재선택을 요구하며 계정 후보를 검색해 자동 적용하지 않는다. |
| 21–30 | Gemini 계열별 최소 잔여, Devin 잔액 전용, MiniMax 청구 합계, Manus 미보고 초기화, Kimi 월간·세션, Kilo 우선순위, Kiro 보너스·초과분, Vertex 지역 분리, Augment 부분 실패, [JetBrains](src/jetbrains.rs) 자동·지정 경계 | MiniMax 청구 이력과 Kiro 컨텍스트는 원래 연결 방식에서 정보를 제공하지 않으면 요약 파일이 필요하다. Kimi·Kiro·Augment의 외부 도구를 자동 실행하거나 웹 로그인 상태를 가져오지 않는다. |
| 31–35 | Moonshot CNY·USD, Amp 구독 및 워크스페이스, T3 미보고 구간, Synthetic 비율과 USD, OpenRouter 30일 활동 중복 제거 | Amp 웹 화면을 자동으로 읽지 않는다. OpenRouter 활동은 공식 호스트와 관리 키가 필요하다. 개별 상품 및 권한별 실응답은 아직 확인하지 않았다. |

`tests/mac-reference.sh`는 고정한 로컬 Swift 빌드와 합성 응답을 비교한다. Kilo의 기본 크레딧 우선순위를 맞춘 후 별도의 보조 구간 예외 없이 원본 대표값과 비교한다. 실제 로그인, 브라우저 세션, 유료 배포를 사용하지 않는다.

저장소 루트에서 다음 명령으로 확인한다.

```sh
(cd rust && cargo test --locked --offline -p coderim-providers -p coderim-contracts)
rust/crates/providers/tests/mac-reference.sh
node rust/crates/providers/tests/script-reference.mjs
```
