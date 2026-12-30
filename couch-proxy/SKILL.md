---
name: couch-proxy
description: advisor 호출 횟수를 요청마다 제한하는 로컬 프록시(mitmdump + advisor 프록시)를 이 컴퓨터(macOS, Linux, Windows)에 설치하고 운영한다. 사용자가 /couch-proxy 를 부르거나 advisor 프록시 설치·상태 확인·끄기·제거를 요청할 때 쓴다.
trigger: /couch-proxy
---

# couch-proxy

아래 `C` 는 문서용 약칭이다. zsh에서는 `node "$HOME/.claude/skills/couch-proxy/cli.mjs" status` 처럼 경로와 인자를 나눠 실행한다. Windows 명령 프롬프트에서는 `node "%USERPROFILE%\.claude\skills\couch-proxy\cli.mjs" status` 를 쓴다.

## 구조

Claude Code → `HTTPS_PROXY`(mitmdump, 8789) → advisor 프록시(8788) → api.anthropic.com 순서로 흐른다. mitmdump 는 api.anthropic.com 의 `POST /v1/messages` 만 프록시로 돌리고 나머지는 그대로 보낸다. 프록시는 advisor 도구 정의에 `max_uses` 를 넣어 요청 한 번에 쓰는 advisor 호출 수를 제한한다.

`ANTHROPIC_BASE_URL` 은 쓰지 않는다. base URL 이 api.anthropic.com 이 아니면 Claude Code 가 Remote Control 을 끈다.

서비스는 macOS 에서 launchd, Linux 에서 systemd 사용자 유닛, Windows 에서 작업 스케줄러(로그온 때 감독 프로세스를 창 없이 실행)로 등록한다.

## 설치

1. `C setup` 을 실행한다. 아직 스킬이 없는 컴퓨터라면 `npx couch-skills@latest proxy setup` 이 설치와 설정을 함께 한다. 이 명령은 settings.json 을 고치고 로그인 때 시작하는 서비스를 등록하니 사용자가 요청했을 때만 실행한다. 옵션은 다음과 같다.
   - `--max-uses N`: 요청 한 번에 허용할 advisor 호출 수(기본 1)
   - `--advisor-model NAME`: settings.json 에 `advisorModel` 이 없을 때만 넣을 값(기본 `fable`)
2. 이 명령은 Python 3.8 이상, mitmdump, 포트, settings.json 의 기존 `HTTPS_PROXY`, Linux 의 `systemctl --user` 를 먼저 확인한다. mitmdump 가 없으면 macOS 는 Homebrew, 그 밖에는 pipx 나 uv 로 설치한다. 하나라도 막히면 아무것도 바꾸지 않고 `error:` 를 출력한다. 그 줄을 사용자에게 그대로 보여 주고 해결 방법을 안내한다. sudo 가 필요한 설치는 대신 실행하지 않고 명령만 알려 준다.
3. 끝에 `route ok` 가 나오면 mitmdump, 프록시, api.anthropic.com 까지 실제 요청이 오간 것이다. 열려 있는 Claude Code 세션을 모두 다시 시작하라고 알린다. 세션은 시작할 때 settings.json 을 읽는다.

같은 명령을 다시 실행하면 업데이트된 프록시 파일과 바뀐 옵션이 반영된다. 바뀐 파일은 `~/.claude/advisor-proxy/backup` 에 남는다.

## 운영

| 명령 | 하는 일 |
| --- | --- |
| `C status` | 서비스 상태와 settings.json 경로 |
| `C health` | 프록시 응답과 현재 `max_uses` |
| `C stats [--days N] [--weekly]` | 기간별 요청 수, advisor 호출·차단 수, 토큰 |
| `C logs [N]` | 프록시와 mitmdump 의 오류 로그 |
| `C restart` | 서비스 재시작 |
| `C disable` | 새 세션이 프록시를 쓰지 않게 settings.json 만 되돌린다 |
| `C stop` | 서비스를 멈춘다 |
| `C enable` | 서비스를 다시 띄우고 settings.json 을 연결한다 |
| `C uninstall` | settings.json 을 되돌리고 서비스를 지운다. 로그와 CA 는 남긴다 |

`stats` 는 설치 기록이 없어도 기존 로그를 읽는다. 통계를 보려고 `setup` 을 실행하지 않는다. `unk`·`adv_unk` 는 비용을 모른다는 뜻이다. 0원으로 읽지 않는다.

끌 때는 `disable` → 열린 세션 재시작 → `stop` 순서를 지킨다. 프록시를 쓰는 세션이 남아 있는데 `stop` 하면 그 세션은 API 에 연결하지 못한다.

## 문제가 생겼을 때

- Claude Code 가 API 에 연결하지 못하면 `C status` 와 `C logs` 를 본다. 바로 복구하려면 `C disable` 후 세션을 다시 시작한다.
- 프록시를 고쳤다면 이 폴더의 `proxy/` 를 고치고 `C setup` 을 다시 실행한다. advisor 정의가 바뀌는 변경은 열린 대화의 도구 정의를 바꾸므로 세션 재시작을 함께 안내한다.
