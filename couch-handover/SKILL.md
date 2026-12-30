---
name: couch-handover
description: 로컬 LLM 대화 세션을 결정론적으로 TOON 파일로 내보낸다. /couch-handover 또는 대화 내보내기·핸드오버 요청에 사용한다.
trigger: /couch-handover
---

# couch-handover

사용자의 요청을 `couch-handover` CLI 인자로 옮겨 실행하고, CLI 가 stderr 에 출력한 경로, 형식, 코드만 전한다. 내보내기는 전부 CLI 가 한다.

## 실행

1. 사용자가 말한 것만 인자로 옮긴다. 말하지 않은 옵션은 붙이지 않는다.

   | 요청 | 인자 |
   | --- | --- |
   | 현재 Claude Code 대화 | `--provider claude` (다른 도구에서 물려받은 세션 ID와 구분) |
   | 특정 세션, 특정 파일 | `--session <id>`, `--input <파일>` |
   | 공급자의 가장 최근 세션 | `--provider claude\|codex\|antigravity --latest` |
   | 특정 폴더의 세션, Antigravity 저장소 | `--cwd <폴더>`, `--host cli\|app\|ide` (`--session` 또는 `--latest` 와 함께) |
   | 최근 N턴, 구간 | `--last <N>`, `--from-turn <N> --to-turn <N>` |
   | 도구 기록, 서브에이전트, 이어 온 이전 세션 | `--include-tools`, `--include-agents`, `--include-ancestors` |
   | 토큰이 적은 형식 | `--format auto` |
   | 토큰 예산에 맞춰 여러 파일로 나누기 | `--format auto --split-tokens <N>` |
   | 저장 위치(나눌 때는 폴더), 클립보드 | `--output <경로>`, `--copy` |
   | 세션 목록 | `couch-handover list` 와 `--provider`, `--cwd`, `--host`. 기본 20개, 전부는 `--all`, 개수는 `--limit <N>` |

   그 밖의 옵션은 `couch-handover --help` 에 있다.
2. 같은 셸에서 실행 파일을 고른 뒤 한 번 실행한다. `h="$HOME/.claude/skills/couch-handover/bin/couch-handover"; [ -x "$h" ] || h=couch-handover` 다음에 `"$h" --provider claude --last 20` 처럼 인자를 따로 준다. 둘 다 없으면 `npx couch-skills@latest install couch-handover` 로 설치하라고 알리고 멈춘다.
3. stderr 의 `output:` 경로, `format:` 줄(`--format auto` 일 때만 나온다)이나 `parts:` 줄(`--split-tokens` 일 때만 나온다), `warning[코드]` 와 `error[코드]` 의 코드만 전한다. 문구는 옮겨 적지 않는다. 전송도 요청받으면 성공한 이번 실행의 출력만 보낸다. 코드의 뜻은 `references/schema.md` 에 있다.

## 실패했을 때

- 세션을 특정하지 못하면(`AMBIGUOUS_SESSION`, `NO_CURRENT_SESSION`, `SESSION_NOT_FOUND` 등) 후보를 보여 주고 사용자가 고르게 한다. 오류에 후보가 없으면 `couch-handover list` 결과를 보여 준다. 사용자가 말한 `--provider`, `--cwd`, `--host` 만 붙이고, 사용자가 요청하지 않으면 `--all` 은 붙이지 않는다. 사용자가 지정한 세션만 다시 실행한다. `--latest` 로 바꿔 실행하지 않는다.
- `OUTPUT_EXISTS` 면 다른 파일 이름을 쓸지 덮어쓸지 묻는다.
- `OUTPUT_HAS_OTHER_FILES` 나 `OUTPUT_NOT_VERIFIED` 면 다른 폴더 이름을 묻는다. 폴더 안의 파일을 지우거나 옮기지 않는다.
- 예산을 말하지 않고 나눠 달라고 하면 파일 하나의 최대 토큰 수를 묻는다. `TOKEN_BUDGET_EXCEEDED` 면 오류에 나온 필요 토큰 수를 전하고 예산을 올릴지 묻는다.
- `UNKNOWN_RECORD` 는 종류와 첫 줄 번호를 함께 알린다. 사용자가 모르는 종류를 빼도 된다고 할 때만 `--allow-unknown` 으로 다시 실행하고 제외 경고를 전한다.
- `AMBIGUOUS_BRANCH` 는 후보를 보여 주고 선택받은 `--branch` 로만 재시도한다.
- 그 밖의 오류는 코드만 전하고 멈춘다. 옵션을 바꿔 다시 시도하지 않는다.

## 하지 않는 것

- `--no-redact` 와 `--force` 를 스스로 붙이지 않는다. 사용자가 직접 말했을 때만 쓴다.
- 내보낸 파일과 원본 대화 파일을 읽지 않는다. 요약, 재작성, 보완도 하지 않는다.
- `--stdout` 은 대화 본문을 컨텍스트로 가져오므로 실행하지 않는다. 필요하면 사용자가 터미널에서 직접 실행할 명령을 준다.
