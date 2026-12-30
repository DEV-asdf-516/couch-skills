# couch-toss

Claude Code 에서 한 작업을 ChatGPT 웹의 프로젝트에 보내 리뷰받는 스킬이다. `/couch-toss chatgpt` 를 한 번 부르면 리뷰, 지적 검증, 수정, 테스트, 재리뷰를 끝날 때까지 반복하고 한국어로 보고한다.

## 시작하기 전에

**OpenAI 약관 위험이 있다.** couch-toss 는 브라우저에서 ChatGPT 를 조작하고 답을 자동으로 복사한다. OpenAI 이용약관은 출력의 자동 추출을 금지하므로 ChatGPT 계정이 제한되거나 해지될 수 있다. 그 위험은 설치해서 쓰는 사람이 진다. 컴퓨터마다 이 위험을 받아들였다고 기록하기 전에는 아무것도 보내지 않는다(`TERMS_RISK_NOT_ACCEPTED`).

리뷰 범위에 든 변경, 실패한 테스트의 로그, 리뷰어가 요청한 저장소 파일과 로그가 설정한 ChatGPT 프로젝트로 전송된다.

필요한 것:

- macOS 또는 Linux, Git 저장소, Claude Code
- Chrome 에 연결된 Claude in Chrome 확장과 ChatGPT 로그인
- `GPT-6.3 Astra` 의 `Extra High` 를 고를 수 있는 ChatGPT 요금제. 2026-12-11 에 `GPT-6` 으로 확인했을 때 Pro 에는 있고 Plus 에는 없었다. `GPT-6.3 Astra` 는 요금제별로 확인하지 않았다.
- 리뷰를 받을 ChatGPT 프로젝트. 미리 만들어 둔다.
- Linux 에서는 클립보드를 읽는 `wl-paste` 나 `xclip`

## 설치

```bash
npx couch-skills@latest install couch-toss
```

저장소에서 설치하려면 Rust 가 필요하다. 저장소 루트에서 실행한다.

```bash
cargo install --locked --path couch-toss
ln -s "$PWD/couch-toss" ~/.claude/skills/couch-toss
```

설치는 아무것도 전송하지 않고 Claude 설정을 바꾸지 않는다. 업데이트해도 `~/.claude/couch-toss` 의 약관 동의 기록은 그대로 남는다.

## 사용법

Claude Code 에서 `/couch-toss chatgpt` 를 부른다. 처음에는 프로젝트 주소와 이름, 약관 위험을 받아들일지 묻는다. 다시 부르면 중단된 리뷰를 이어 가고, 완료된 뒤라면 같은 채팅에서 새 리뷰를 시작한다.

리뷰는 Claude Code 대화에서 스킬로 시작한다. 스킬의 훅이 세션을 확인하지 못하면 `HOOK_NOT_ACTIVE` 로 멈춘다.

### 리뷰 범위

이전 작업이 없는 대화에서 부르면 기준 커밋과 달라진 경로를 모두 리뷰한다. `.couch/config.yml` 은 뺀다. 무엇을 리뷰할지 묻지 않으므로, 빼고 싶은 변경은 부르기 전에 따로 치워 둔다. 이전 작업이 있는 대화에서 부르면 넘겨받은 새 세션이 그 작업의 변경만 고른다.

### 끝나는 때

리뷰는 고칠 것이 남지 않을 때까지 계속한다. 리뷰 횟수와 전체 시간에는 한도가 없으므로, 새 지적이 계속 나오면 사용량도 계속 늘어난다. 멈추려면 `couch-toss stop` 을 실행해 달라고 한다.

진전 없는 반복, 리뷰 한 번의 자료 요청과 형식 수정, 세션 교체, 답을 기다리는 시간은 아래 `limits` 값에 이르면 `LIMIT_REACHED` 로 멈춘다. 멈춘 리뷰는 언제든 다시 불러 이어 갈 수 있다.

### 설정

`setup` 이 저장소에 `.couch/config.yml` 을 만든다. 모르는 항목이 있거나 값이 맞지 않으면 전송 전에 멈춘다.

| 항목 | 기본값 | 뜻 |
| --- | --- | --- |
| `project_url`, `project_name` | 없음 | 리뷰를 받을 ChatGPT 프로젝트. 다른 프로젝트나 일반 채팅으로는 보내지 않는다 |
| `model`, `effort`, `transport` | `GPT-6.3 Astra`, `Extra High`, `browser` | 다른 값은 쓸 수 없다 |
| `limits.max_context_requests` | 5 | 리뷰 한 번에서 리뷰어의 추가 자료 요청에 답하는 횟수 |
| `limits.max_no_progress_rounds` | 2 | 진전 없이 반복하는 리뷰 횟수. 새 세션이 시킨 일을 하지 않고 턴을 끝낸 횟수도 따로 세며, 중간에 진전이 있으면 0부터 다시 센다 |
| `limits.max_format_corrections` | 2 | 리뷰 한 번에서 형식이 틀린 답을 다시 받는 횟수 |
| `limits.max_rotations` | 10 | Claude 세션 교체 횟수 |
| `limits.max_reply_minutes` | 60 | 답 하나를 기다리는 시간(분) |
| `limits.max_message_bytes` | 10000000 | 메시지 하나에 붙이는 자료의 크기(바이트) |
| `limits.max_reply_bytes` | 262144 | 답 하나의 크기(바이트). 1024~10000000 |
| `rotation.warning_tokens` | 350000 | 컨텍스트 크기 경고 기준 |
| `rotation.early_threshold_tokens` | 없음 | 40만 토큰보다 먼저 세션을 교체하는 기준 |
| `rotation.bootstrap_budget_tokens` | 16000 | 새 세션의 첫 입력 예산 |
| `rotation.quiet_wait_seconds` | 60 | 교체 전에 현재 세션의 턴이 끝나기를 기다리는 시간(초). 1~600 |
| `rotation.ready_wait_seconds` | 60 | 새 세션이 준비되기를 기다리는 시간(초). 1~600 |
| `rotation.previous_exit_wait_seconds` | 70 | 이전 작업 세션의 프로세스가 끝나기를 기다리는 시간(초). 1~600 |

## 답을 기다리는 동안

ChatGPT 가 답하는 동안 작업 세션은 모델을 쓰지 않는다. `run` 은 브라우저 세션이 끝나기만 기다린다.

모델을 쓰는 것은 브라우저 세션 하나다. Claude Haiku 5.5 가 답이 끝났는지 30초마다 확인하며, `max_reply_minutes` 까지 기다린다. 답이 늦을수록 확인 횟수와 비용이 늘어난다. 2026-12-11 의 시험 전송에서는 한 번 보내고 답을 받는 데 0.03~0.04 달러가 들었다. 오래 기다릴 때의 비용은 재지 않았다.

브라우저 프로세스를 기다리는 시간은 시작부터 종료 확인까지 최대 `max_reply_minutes` 에 10분 10초를 더한 값이다. 마지막 10초는 강제 종료한 프로세스가 끝났는지 확인하는 시간이다. 파일을 쓰고 프로세스를 시작하는 시간은 여기에 들어가지 않는다.

답은 클립보드를 거쳐 저장되므로 클립보드에 있던 내용이 답으로 바뀐다.

## 세션 교체

- 처음 부른 대화에 이전 작업이 있으면 새 Claude 세션이 일을 넘겨받는다. 빈 대화는 그대로 쓴다.
- 컨텍스트가 40만 토큰에 이르면 새 세션으로 교체한다. 리뷰, 채팅, 남은 지적과 한도는 이어진다.
- 교체된 뒤 원래 대화는 리뷰가 끝날 때까지 읽기와 `couch-toss` 명령만 할 수 있다. 보고서는 원래 대화에 나온다.
- 보고서의 `claude --resume <세션 ID>` 로 새 세션을 열 수 있다. 권한 문제를 해결한 뒤 리뷰를 시작한 대화에서 다시 실행한다. 멈춘 동안 `check` 와 `resolve` 는 `RUN_STOPPED` 를 반환한다.
- 세션이 바뀐 뒤 `BLOCKED_SECRET` 으로 멈추면 처음 대화에서도 사용자가 전송을 허락한 경로와 SHA-256으로 `allow` 를 실행할 수 있다. 마지막 중단 보고서에 나온 조합만 허용한다.

자동 압축이 먼저 실행되면 40만 토큰 기준을 지킬 수 없어 `THRESHOLD_UNREACHABLE` 로 멈춘다. 이때는 `/autocompact 1M` 으로 사용하는 모델의 `autoCompactWindow` 를 1000000 으로 올리거나 `rotation.early_threshold_tokens` 를 정한다.

새 세션은 원래 대화와 같은 모델, effort, 권한 모드로 시작하며 권한을 늘리지 않는다. 화면에서 승인할 사람이 없으므로 승인이 필요한 호출은 거부되고 `BLOCKED_PERMISSION` 으로 멈춘다. `couch-toss` 의 `scope`, `check`, `resolve`, `turns` 명령과 수정에 필요한 도구를 권한 모드나 사용자 권한 규칙으로 미리 허용해 둔다.

## 비밀값 검사

보내는 글과 파일을 모두 검사한다. API 키, private key, 인증 헤더, `.env` 같은 파일, 이메일 주소, 전화번호, 검사할 수 없는 바이너리가 있으면 `BLOCKED_SECRET` 으로 멈추고 경로와 규칙을 알린다. PNG 는 모든 바이트가 픽셀과 색 정보 청크로 설명될 때만 통과한다. 글 청크(`tEXt`, `zTXt`, `iTXt`), `eXIf`, `iCCP`, 모르는 청크, CRC 오류, `IEND` 뒤 바이트가 있거나 패치가 `delta` 로 실려 내용을 복원할 수 없으면 바이너리로 막는다. 통과한 PNG 도 픽셀은 검사하지 않으므로 보고서의 미검증 항목에 남는다. 내용을 몰래 빼고 보내지 않는다. 사용자가 허락하면 그 경로와 그 내용만 통과한다.

**검사가 모든 비밀값을 찾지는 못한다.** 짧거나 특이하게 적힌 값은 통과할 수 있다.

- 이름으로만 알아볼 수 있는 8자 미만의 값
- 함수 호출이나 식 안에 적힌 값
- 코드 파일에 따옴표 없이 적힌 값
- 로그나 텍스트 파일에 따옴표 없이 `password: 값` 으로 적힌 값

## 기록

리뷰 상태와 보낸 자료는 저장소의 `.git/couch-toss` 에 있다. 크기가 큰 자료는 리뷰가 끝나고 30일이 지난 뒤 다음 실행 때 지운다. 약관 동의는 `~/.claude/couch-toss` 에 있다.

## 확인한 범위

- 자동 테스트는 가짜 `claude` 와 클립보드 프로그램을 쓴다.
- 브라우저 조작은 2026-12-11 에 macOS, Pro 계정, 한국어 화면에서 시험 전송으로 확인했다. ChatGPT 화면이 바뀌면 `BLOCKED_TRANSPORT` 로 멈출 수 있다.
- ChatGPT 화면에는 답한 모델이 나오지 않는다. 보고서에는 화면에서 고른 값만 적고 실제 응답 모델은 `UNVERIFIABLE` 로 남긴다.
- Linux 와 x86-64 는 확인하지 않았다.

## 문서

- [references/protocol.md](references/protocol.md): 메시지, 상태, 오류 코드, 한도
- [references/performance.md](references/performance.md): 전송 크기와 추정 토큰

## 개발

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
```
