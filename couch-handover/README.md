# couch-handover

로컬에 저장된 LLM 대화 세션을 TOON 파일 하나로 내보내는 CLI 다. `--format auto` 를 붙이면 TOON, JSON, 둘을 섞은 형식 중 하나를 토큰 수로 골라 내보낸다. `--split-tokens` 를 더하면 정한 토큰 수를 넘지 않는 파일 여러 개로 나눈다. 만든 파일을 다른 LLM 세션에 첨부해 대화를 넘길 수 있다.

- Claude Code, Codex, Google Antigravity 의 로컬 기록을 읽는다.
- LLM, 네트워크, 에이전트 CLI 를 쓰지 않는다. 요약하지 않고 원문을 그대로 옮긴다.
- 같은 입력, 옵션, 버전이면 같은 바이트를 출력한다.
- 원본 대화 파일과 에이전트 설정을 바꾸지 않는다.

## 설치

macOS 와 Linux(x64, arm64)에는 미리 빌드한 바이너리를 npm 으로 설치한다. Rust 는 필요 없다.

```bash
npx couch-skills@latest install couch-handover
```

바이너리는 `~/.claude/skills/couch-handover/bin/couch-handover` 에 있다. 아래 예시처럼 이름만으로 실행하려면 이 `bin` 폴더를 `PATH` 에 더한다.

### 소스에서 빌드

Rust 가 필요하다. 1.100.1 에서 빌드를 확인했고, 의존성이 요구하는 최소 버전은 1.88 이다. 저장소 루트에서 실행한다.

```bash
cargo install --locked --path couch-handover
```

단일 바이너리만 만들려면 `cargo build --release --locked --manifest-path couch-handover/Cargo.toml` 을 실행하고 `couch-handover/target/release/couch-handover` 를 쓴다.

설치할 때는 의존성을 내려받으므로 네트워크가 필요하다. 설치한 뒤 실행할 때는 네트워크와 API 키가 필요 없다. 설치는 훅을 추가하거나 기존 설정을 바꾸지 않는다.

## 사용법

```bash
# 세션 찾기 (텍스트는 최근 20개까지, 나머지는 "... K more" 줄로 알린다)
couch-handover list
couch-handover list --provider codex --cwd /path/to/project
couch-handover list --limit 50   # 최근 50개
couch-handover list --all        # 전부

# 세션이나 파일을 지정해 ./handover.toon 으로 내보내기
couch-handover --session <id>
couch-handover --provider codex --input /path/to/rollout.jsonl
couch-handover --provider antigravity --session <id> --host app
couch-handover --provider claude --cwd /path/to/project --latest

# 일부 턴만: 최근 20턴, 또는 5~12턴
couch-handover --session <id> --last 20
couch-handover --session <id> --from-turn 5 --to-turn 12

# 도구 기록, 서브에이전트, 이어 온 이전 세션 포함
couch-handover --session <id> --include-tools --include-agents
couch-handover --session <id> --include-ancestors

# 토큰 수를 세어 형식을 고르기
couch-handover --session <id> --format auto

# 파일 하나가 50,000 토큰을 넘지 않게 나누어 ./handover/ 에 쓰기
couch-handover --session <id> --format auto --split-tokens 50000

# 출력 대상
couch-handover --session <id> --output notes/handover.toon
couch-handover --session <id> --stdout
couch-handover --session <id> --copy
```

- 세션을 지정하지 않으면 현재 세션을 내보낸다. Claude Code 나 Codex 가 환경 변수로 알려 준 세션 ID, 기록 파일, 작업 폴더가 모두 맞을 때만 된다. 확인할 수 없으면 추측하지 않고 실패한다. 훅에서는 `--hook-stdin` 으로 훅이 준 JSON 을 넘길 수 있다.
- 기본 출력에는 사용자와 어시스턴트의 글만 들어간다. 빠진 기록은 이유별 개수로 문서에 남는다.
- 같은 내용의 파일이 이미 있으면 성공으로 끝난다. 내용이 다르면 실패하고, 덮어쓰려면 `--force` 를 붙인다. 출력 파일 권한은 0600 이다. 이미 있던 같은 내용의 파일이나 폴더를 다른 사용자가 열 수 있으면 권한은 그대로 두고 `OUTPUT_NOT_PRIVATE` 경고를 낸다.
- 파일로 쓰면 경로, SHA-256, 경고를 stderr 에 출력한다. `--stdout` 이면 stdout 에는 문서만 나온다.
- `--max-bytes` 를 넘으면 내용을 자르지 않고 실패한다. TOON 은 구조를 표현하는 형식이며 긴 본문을 줄여 주지 않는다.
- `--format auto` 는 문서 전체를 TOON, 공백 없는 JSON, 혼합 형식으로 각각 만들어 토큰 수를 센다. TOON 과 JSON 중 적은 쪽을 쓰고, 혼합 형식은 그보다 1 % 이상 적을 때만 쓴다. 고른 형식과 토큰 수는 stderr 에 나온다. 기본 파일 이름은 고른 형식을 따라 `./handover.toon`, `./handover.json`, `./handover.txt`(혼합 형식) 중 하나다. `--output` 으로 준 이름은 그대로 쓴다.
- 토큰은 `o200k_base` 로 센다. Claude, Gemini 처럼 다른 토크나이저를 쓰는 모델에서는 어느 형식이 적은지 달라질 수 있다.
- 혼합 형식은 표준 TOON 이 아니므로 TOON 파서로 읽을 수 없다. 형식은 [references/schema.md](references/schema.md#auto-format) 에 있다.
- `--split-tokens <N>` 은 `manifest.json` 과 `part-0001.json` 같은 파트 파일을 폴더 하나에 쓴다. 폴더는 기본이 `./handover` 이고 `--output` 으로 바꾼다. 파트마다 TOON, JSON, 혼합 형식을 따로 고르고, 헤더를 포함한 파일 전체의 토큰 수가 N 이하인지 확인한다.
- 나눌 때는 사용자 턴을 한 파트에 둔다. 턴 하나가 N 을 넘으면 도구 호출과 결과를 묶은 채로 자르고, 그래도 넘으면 이벤트 단위로 자른다. 이벤트 하나가 N 을 넘으면 내용을 자르지 않고 실패하며, 필요한 토큰 수를 알려 준다.
- 파트를 모두 첨부하면 한 파일을 첨부할 때와 토큰 수가 거의 같다. `manifest.json` 의 `seq`, `turn_id` 범위를 보고 필요한 파트만 골라 첨부하는 용도다.
- 폴더가 이미 있고 내용이 다르면 실패한다. `--force` 를 붙이면 폴더를 통째로 바꾸고 예전 파트를 남기지 않는다. 바꾸기 전에 기존 파트를 모두 읽어, 이 도구가 만든 내용 그대로인지 확인한다. 파트나 `manifest.json` 을 고쳤거나 다른 파일이 섞인 폴더는 `--force` 로도 바꾸지 않는다. 이때는 `--output` 으로 다른 폴더를 지정한다.
- 전체 옵션은 `couch-handover --help` 에 있다.

스킬로 쓰려면 이 폴더를 에이전트의 스킬 폴더에 연결하고 `/couch-handover` 를 부른다. 스킬은 CLI 를 실행하고 결과 경로와 코드만 전한다. 스킬을 부르는 대화 자체는 모델을 쓰지만 내보내기는 모델을 쓰지 않는다. 모델을 전혀 쓰지 않으려면 터미널에서 직접 실행한다.

## 마스킹

API 키, 토큰, 인증 헤더, private key, 비밀번호 값은 `[REDACTED:<규칙 ID>]` 로 바뀐다. `--redact-rules <파일>` 로 규칙을 더할 수 있고, `--no-redact` 는 마스킹을 모두 끈다.

정해진 형태만 찾으므로 비밀 정보를 전부 찾아낸다고 보장하지 않는다. 예를 들어 URL 안의 비밀번호는 기본 규칙으로 가려지지 않는다. 원문에 적힌 파일 경로도 그대로 남는다. 파일을 남에게 주기 전에 내용을 확인해야 한다.

## 지원 범위

| 대상 | 상태 |
| --- | --- |
| Claude Code 2.1.227 ~ 2.1.346 | 실제 기록으로 형식 확인 |
| Codex 0.139.0 ~ 0.174.0-alpha.17 | 실제 기록으로 형식 확인 |
| Antigravity `~/.gemini/antigravity` | VS Code 확장 1.14.0 의 기록으로 형식 확인. App 자체는 미검증 |
| Antigravity CLI, 독립 실행형 IDE | 미검증. 같은 행 형식으로 엄격하게 읽고 `unverified` 로 표시 |
| Antigravity 의 SQLite, `.pb` 저장소 | 미지원. 실패로 보고 |

확인한 범위 밖의 버전은 `unverified` 로 표시하고 경고한다. 모르는 기록 형식을 만나면 실패한다. `--allow-unknown` 을 붙이면 그 기록만 빼고 개수를 남긴다.

| 플랫폼 | 상태 |
| --- | --- |
| macOS 26.5 (arm64) | 빌드와 테스트 통과 |
| Linux (arm64, Debian 컨테이너) | 빌드와 테스트 통과. 실제 `wl-copy`, `xclip` 은 미확인(테스트는 가짜 프로그램을 쓴다) |
| macOS, Linux 의 x86-64 | 미확인 |
| Windows | 미지원. 파일 권한과 파일 식별에 Unix 기능을 쓰므로 빌드되지 않는다 |

## 문서

- [references/schema.md](references/schema.md): 출력 필드, `auto` 형식과 혼합 형식, 파트와 manifest, 경고와 오류 코드, 종료 코드, 버전 정책
- [references/providers.md](references/providers.md): 공급자별 형식, 기록 종류별 처리, 미지원 형식
- [references/performance.md](references/performance.md): 시간, 메모리, 크기, 토큰 수 측정값

## 개발

```bash
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo build --release --locked
```

테스트는 지어낸 기록만 쓰고 실제 대화 폴더를 읽지 않는다. 측정은 릴리스 빌드 뒤에 `cargo run --release --locked --example measure` 로 다시 할 수 있다.

자동 테스트 밖에서 확인한 것:

- 시스템 샌드박스로 네트워크를 막은 macOS 에서 세 공급자의 내보내기가 성공하고 해시가 같았다.
- `tests/snapshots/` 의 TOON 파일을 다른 구현인 공식 JavaScript 라이브러리 `@toon-format/toon` 4.4.0 의 strict 모드로 해석한 결과가 `--format json` 출력과 같았다.
