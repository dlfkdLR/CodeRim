# CodeRim 데스크톱 브라우저 로그인

브라우저 로그인은 사용자가 직접 만든 **CodeRim 전용 OAuth 앱**으로만 사용한다. 등록된 클라이언트의 ID 형식은 검사하지만, 문자열만으로 앱 소유자를 증명할 수는 없다. 기본 클라이언트 ID나 비밀값을 배포하지 않는다. 다른 앱의 설정, 로그인 세션, 브라우저 쿠키, 에디터 프로필을 읽거나 빌려 쓰지 않는다. 브라우저에서 앱 이름과 요청 권한을 확인하고 본인이 시작한 로그인만 승인한다.

## macOS 계정 관리

Mac 데스크톱은 앱 실행, 잠자기 해제, **모두 새로고침** 때 Codex와 Claude Code를 확인한다. **일반 → 새로고침 → 수동**에서는 주기적인 확인을 생략한다. 이때 새 기록을 읽으려면 **모두 새로고침**(⌘R)을 누른다. 독립된 시험용 데이터 폴더를 지정한 실행과 오프라인 CLI에서는 자동 감지를 하지 않는다.

Codex는 서명을 검증한 공식 도구에 `account/read`를 요청하고 Claude Code는 로컬 계정 메타데이터를 확인한다. Codex가 로그인 방식만 알려 주거나 기기에 내용이 있는 세션 로그만 있어도 기기 사용량 수집을 시작할 수 있다. 로그인 방식과 로그만으로는 계정 신원을 확인하거나 프로필을 저장할 수 없다. 자동 감지는 계정 한도나 ChatGPT 이력 조회를 켜지 않으며, 선택한 프로필과 수집 중지·연결 해제 설정을 유지한다. iPhone과 페어링한 상태에서는 새 서비스를 자동으로 추가하지 않는다.

**일반 → 이 Mac → 계정 관리**에서 확인된 로그인을 볼 수 있다. 공식 도구에서 계정을 바꿨다면 원형 화살표(**로그인 다시 확인**)를 누른다. **따로 저장**을 누르면 표시된 계정과 워크스페이스를 다시 확인한 뒤 시험판의 키체인에 프로필 참조를 저장한다. 감지하거나 저장해도 CLI의 기본 로그인은 바뀌지 않는다. **로그인 폴더 열기…**로 기존 프로필을 선택하거나 **＋ 계정 추가…**로 공식 로그인 절차를 바로 시작할 수 있다. 새 로그인마다 `~/Library/Application Support/CodeRim Profiles/` 아래에 다른 전용 폴더를 만든다. 프로필을 목록에서 지워도 도구가 관리하는 파일은 삭제하지 않는다.

Codex 공식 로그인은 서명을 확인한 CLI의 `app-server`에서 시작한다. **브라우저 열기**로 이 Mac에서 마치거나 **링크 복사**로 본인의 다른 컴퓨터에서 로그인할 수 있다. 다른 컴퓨터의 브라우저가 로컬 페이지에 연결하지 못해도 주소창의 전체 반환 주소를 **주소 붙여넣기…**에 입력한다. 두 주소는 공유하지 않는다. 앱은 시작 시 지정된 루프백 주소와 경로, 일회성 `state`가 일치할 때만 코드와 `state`를 해당 로컬 포트에 보낸다. 임의 주소를 열거나 리디렉션을 따르지 않는다. 같은 요청의 완료 알림과 공식 도구의 계정 확인을 모두 받아야 프로필을 저장한다. 취소하거나 5분이 지나면 대기를 끝낸다.

### Mac에서 저장한 Codex 계정으로 전환

**전환…**은 기본 폴더에서 파일 방식으로 관리하는 ChatGPT 로그인을 바꾼다. 검토 시 공식 CLI의 계정과 저장한 참조를 대조하고 실제 로그인 설정과 조직의 워크스페이스 정책을 확인한다. 사용자가 확정하면 한도 조회와 계정별 이력 공유를 멈춘다. 실행 중이던 서명된 Codex 앱에만 정상 종료를 요청한다. CLI와 편집기를 강제 종료하지 않는다.

[macOS 로그인 처리](../../platform/macos/src/native/desktop/login.rs)는 종료 후 갱신된 이전 로그인을 전용 폴더에 보관하고 키체인 참조를 다시 확인한다. 계정이 바뀌었거나 로그인 파일이 사용 중이면 기본 파일을 교체하지 않는다. 파일 소유자, 권한과 링크를 검사하고 같은 디렉터리의 소유자 전용 파일로 원자적으로 교체한다. 설정, 세션 기록, 사용자가 추가한 외부 폴더에는 로그인 파일을 덮어쓰지 않는다. 새 기본 로그인과 워크스페이스를 검증한 뒤에만 한도 조회를 재개하고 실행 중이던 앱을 다시 연다. 취소하면 이전 계정을 다시 확인한 뒤 설정을 복원한다. **한도 보기**와 **모니터링만 변경…**은 로그인 파일을 바꾸지 않는다.

Rust 앱은 이전 Swift 앱의 키체인을 조회하지 않는다. 이전 버전에서 가져온 계정 참조는 로그인 폴더로 취급하지 않는다. 사용 기록을 이전해도 계정과 인증 정보는 가져오지 않는다.

## GitHub Copilot

1. GitHub의 개발자 설정에서 CodeRim용 **OAuth App**을 등록하고 **Enable Device Flow**를 켠다. 등록 화면의 홈페이지와 콜백은 앱 소유자가 관리하는 주소로 지정한다. 이 흐름은 등록 화면의 콜백으로 코드를 받지 않는다. [GitHub 앱 등록 절차](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/creating-an-oauth-app)
2. CodeRim의 Copilot(`copilot`) 설정에 해당 앱의 `oauth_client_id`만 입력한다. GitHub에는 클라이언트 비밀값을 사용하지 않는다.
3. 브라우저 로그인을 시작한 뒤 CodeRim에 표시된 일회용 코드를 [GitHub 기기 인증 페이지](https://github.com/login/device)에서 직접 입력한다. 화면 공유, 로그, 지원 요청에 코드를 포함하지 않는다. 요청 범위는 사용자 프로필을 읽는 `read:user` 하나다. 저장소나 조직 관리 권한은 요청하지 않는다. [GitHub OAuth 범위](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/scopes-for-oauth-apps)

공식 [GitHub 기기 인증 절차](https://docs.github.com/en/apps/oauth-apps/building-oauth-apps/authorizing-oauth-apps)와 [RFC 8628](https://datatracker.ietf.org/doc/html/rfc8628)에 따라 응답 간격과 최소 5초 중 큰 값으로 폴링한다. `slow_down`은 최소 5초를 더하고 서버가 지정한 더 긴 간격을 따른다. 일시적 연결 오류와 429·5xx 응답에 한해 대기 시간을 늘려 최대 두 번 재시도한다. 만료 시각은 서버 지정 시간과 15분 중 먼저 오는 시점이다.

인증 성공만으로 Copilot 사용량 조회 권한이 보장되지는 않는다. 기존 조회 경로 `/copilot_internal/user`에 필요한 범위는 [공개 Copilot API 목록](https://docs.github.com/en/rest/copilot)이나 [과금 API 문서](https://docs.github.com/en/rest/billing/usage)에서 확인되지 않는다. 접근이 거절되면 자동으로 권한을 확대하지 않는다.

## Google Antigravity와 Gemini CLI

1. 본인이 관리하는 Google Cloud 프로젝트에서 CodeRim용 동의 화면과 대상 사용자를 설정한다. 테스트 상태라면 허용할 계정을 테스트 사용자로 등록한다. **Desktop app** 유형의 OAuth 클라이언트를 만든다. 조직의 접근 정책, 외부 배포 시 앱 검증 조건도 확인한다. [Google 데스크톱 OAuth 안내](https://developers.google.com/identity/protocols/oauth2/native-app), [Google OAuth 정책](https://developers.google.com/identity/protocols/oauth2/policies)
2. Antigravity(`gemini`) 또는 Gemini CLI(`gemini-cli`) 설정에 해당 클라이언트의 `oauth_client_id`와 필요한 경우 `oauth_client_secret`을 입력한다. 비밀값은 Google의 토큰 교환 요청 본문에만 들어간다. 데스크톱 클라이언트의 비밀값을 단독 신뢰 수단으로 삼지 않는다.
3. 시스템 브라우저에서 사용할 계정과 동의 범위를 확인한다. 로컬 기기의 브라우저에서 `http://127.0.0.1:<임시 포트>/callback`으로 돌아올 수 있어야 한다. 웹 애플리케이션용 클라이언트, 다른 기기에서 여는 링크, 조직이 차단한 루프백 연결은 사용할 수 없다.

**권한에 주의한다.** 요청하는 단일 범위 `https://www.googleapis.com/auth/cloud-platform`은 계정의 IAM 권한 내에서 Google Cloud 데이터 조회 외에 변경·설정·삭제와 계정 이메일 확인까지 허용할 수 있다. 사용량 조회만 허용하는 권한으로 간주하면 안 된다. 권한이 제한된 계정과 프로젝트를 사용하고 이 범위에 동의할 수 없다면 승인을 취소한다. [Google 공식 OAuth 범위 목록](https://developers.google.com/identity/protocols/oauth2/scopes)

더 좁은 `cloud-platform.read-only`가 존재하지만 메서드별 지원이 필요하다. CodeRim이 조회하는 `cloudcode-pa.googleapis.com/v1internal`의 `loadCodeAssist`, `fetchAvailableModels`, `retrieveUserQuota`는 [공개 Gemini for Google Cloud API 목록](https://docs.cloud.google.com/gemini/docs/api/reference/rest)에 등재되어 있지 않다. 세 메서드에서 읽기 전용 범위를 허용한다는 공식 근거를 확인하지 못했다. [Google Cloud 인증 문서](https://docs.cloud.google.com/docs/authentication)와 [공개 Gemini 조회 메서드의 OAuth 범위](https://docs.cloud.google.com/gemini/docs/api/reference/rest/v1/projects.locations.loggingSettings.settingBindings/get)를 참고해 단일 Cloud 범위를 선택했다. 이는 내부 메서드의 최소 필요 권한이나 동작을 보장하지 않는다. 계정·프로젝트·클라이언트별 제한으로 인증 후에도 조회가 거절될 수 있다.

## 데이터 처리와 취소

- 작업 스레드에서 `signin::sign_in`을 한 번 호출한다. UI는 이번 요청의 `Prompt`만 전달받는다. 프롬프트와 취소 플래그를 다른 계정이나 재시도에 재사용하지 않는다.
- Google은 매번 별도 루프백 리스너, 임의의 32바이트 `state`와 별도 32바이트 PKCE verifier를 만든다. S256만 허용하고 메서드·호스트·경로·중복 필드·상태와 응답에 포함된 발급자를 검사한다. 콜백 수신 후 리스너를 닫고 일회용 코드를 한 번만 교환한다. 승인 제한은 5분이다. [Google 권장 사항](https://developers.google.com/identity/protocols/oauth2/resources/best-practices), [RFC 7636](https://datatracker.ietf.org/doc/html/rfc7636), [RFC 8252](https://datatracker.ietf.org/doc/html/rfc8252)
- 원격 POST 대상은 GitHub 기기 코드·토큰 및 Google 토큰의 고정 HTTPS 주소뿐이다. 리디렉션과 자동 재전송을 끄고, 요청당 6초·응답 32 KiB·콜백 16 KiB로 제한한다. 취소 시 네트워크 대기와 폴링을 중단하고 늦게 도착한 성공도 폐기한다.
- 토큰, 전체 인증 URL, 응답 원문, 승인 코드, 검증값은 진단 메시지에 넣지 않는다. 성공하면 액세스 토큰 문자열만 반환한다. 호출자는 반환값 자체를 디버그 출력하지 않고 현재 계정과 작업이 유효한 경우에만 OS 보관소에 넣는다. Google에는 `access_type=online`을 요청하며, 어느 서비스에서도 갱신 토큰과 ID 토큰을 저장하지 않는다. 만료되면 새로 로그인한다. 앱에서 값을 지워도 서버 측 승인이 취소되지는 않으므로 완전한 연결 해제에는 공급자의 앱 권한 관리 화면에서 취소가 필요하다.

## 합성 검증과 의존성

`rust/`에서 아래 명령으로 확인한다. 실제 서비스 요청, 계정, 브라우저, 보관소 없이 모의 HTTP 응답과 로컬 루프백만 사용한다. 고정 요청 주소와 POST 형식, 정상 승인, 거절, 만료, 취소, 지연 응답, 폴링·재시도, 비정상 응답과 콜백, 동시 요청 분리, 민감값 비노출을 검증한다.

```sh
CARGO_BUILD_JOBS=2 CARGO_NET_OFFLINE=true cargo test --locked -p coderim-runtime --lib signin::
CARGO_BUILD_JOBS=2 CARGO_NET_OFFLINE=true cargo clippy --locked -p coderim-runtime --all-targets -- -D warnings
CARGO_BUILD_JOBS=2 CARGO_NET_OFFLINE=true python3 -B dependencies.py
```

기존 잠금 파일의 패키지만 직접 참조했다. `base64 0.22.1`(패딩 없는 URL 인코딩), `httparse 1.10.1`(루프백 HTTP 파싱), `subtle 2.6.1`(상태 비교), `tokio 1.55.1`(취소 가능한 요청), `url 2.5.9`(쿼리 처리), `zeroize 1.9.2`의 serde 기능(민감한 임시 버퍼 정리)을 사용한다. 난수·해시·TLS는 기존 `getrandom`, `sha2`, `reqwest`의 구현을 사용한다. 외부 패키지는 추가되지 않았다.

`python3 -B dependencies.py --write`로 잠긴 아카이브 255개의 원본·체크섬·라이선스 선언을 확인했다. [의존성 목록](../../dependencies.csv)의 변경 전후 SHA-256은 `31fb38fb7a3a7901cb37bc6412055ad9df5cc3f36565e8059714ce7b72a9f921`로 동일했다. 해당 검증은 실계정의 인증과 사용량 조회 성공을 의미하지 않는다.
