# couch-proxy

Claude Code의 advisor 호출 수를 요청마다 제한하는 로컬 프록시입니다. macOS, Linux, Windows에서 동작합니다.

## 동작 방식

```
Claude Code ─HTTPS_PROXY→ mitmdump (127.0.0.1:8789) → advisor 프록시 (127.0.0.1:8788) → api.anthropic.com
```

- mitmdump는 api.anthropic.com의 `POST /v1/messages`만 advisor 프록시로 보냅니다. 다른 요청은 그대로 통과합니다.
- advisor 프록시는 요청의 advisor 도구 정의에 `max_uses`를 넣습니다. 대화 중에 정의가 바뀌면 캐시가 깨지므로 모든 요청에 같은 값을 넣습니다.
- `ANTHROPIC_BASE_URL`을 바꾸지 않습니다. base URL이 api.anthropic.com이 아니면 Claude Code가 Remote Control을 끄기 때문입니다.
- 두 프로그램은 로그인할 때 시작되고, 죽으면 다시 뜹니다.

| OS | 서비스 | 이름 |
| --- | --- | --- |
| macOS | launchd 사용자 에이전트 | `com.couch-skills.advisor-proxy`, `com.couch-skills.advisor-mitm` |
| Linux | systemd 사용자 유닛 | `com.couch-skills.advisor-proxy.service`, `com.couch-skills.advisor-mitm.service` |
| Windows | 작업 스케줄러(로그온 트리거) | `com.couch-skills.advisor` 작업이 감독 프로세스를 창 없이 띄우고, 감독 프로세스가 두 프로그램을 다시 띄웁니다 |

## 필요한 것

- Node.js 24 이상
- Python 3.8 이상. Windows는 python.org 설치본을 권장합니다.
- mitmproxy. 없으면 setup이 macOS에서는 Homebrew로, 그 밖에는 pipx나 uv로 설치합니다. 셋 다 없으면 [mitmproxy.org](https://mitmproxy.org)에서 설치한 뒤 다시 실행합니다.
- Linux는 `systemctl --user`가 동작해야 합니다. systemd 없는 WSL과 컨테이너에서는 setup이 멈춥니다.

## 설치

macOS, Linux, Windows 모두 같은 명령입니다.

```bash
npx couch-skills@latest proxy setup
```

스킬을 설치한 다음 아래 순서로 설정합니다. 1~2단계에서 막히면 아무것도 바꾸지 않고 멈춥니다. 처음 설치하다 3~4단계에서 막히면 등록한 서비스를 지우고 멈춥니다. 복사한 파일은 `~/.claude/advisor-proxy`에 남습니다. 이미 설치된 상태에서 다시 실행하다 3~4단계에서 막히면 이전 파일, 서비스 정의 파일, `settings.json`을 그대로 되돌리고, 서비스도 실행·자동 시작 여부를 이전 상태로 맞춥니다. 같은 이름의 서비스가 있는데 실행 파일과 인자가 `couch-proxy.json`에 기록된 명령과 정확히 같지 않으면 couch-proxy가 만든 것인지 알 수 없으므로 setup과 uninstall이 손대지 않고 멈춥니다. `settings.json`은 5단계에서만 바꿉니다.

1. Python과 mitmdump를 찾고, mitmdump가 없으면 설치합니다.
2. 포트 8788, 8789가 비어 있는지, `settings.json`에 다른 `HTTPS_PROXY`가 없는지 확인합니다.
3. 프록시 파일을 `~/.claude/advisor-proxy`에 복사하고 서비스를 등록합니다. mitmdump가 이 폴더에 이 컴퓨터 전용 CA를 만듭니다.
4. mitmdump와 프록시를 거쳐 api.anthropic.com에 실제 요청을 보내고, 요청이 프록시 로그에 남았는지 확인합니다.
5. `~/.claude/settings.json`을 백업하고 `env`에 `HTTPS_PROXY`, `NO_PROXY`, `NODE_EXTRA_CA_CERTS`를 넣습니다. `advisorModel`이 없으면 `fable`을 넣습니다. 바꾸기 전 값은 `couch-proxy.json`에 적어 두고 `disable`과 `uninstall`이 되돌립니다. setup 뒤에 사용자가 바꾼 값은 그대로 둡니다. `couch-proxy.json`에 기록이 없으면 어느 값을 setup이 넣었는지 알 수 없으므로 `settings.json`을 건드리지 않고 알리기만 합니다.

끝나면 열려 있는 Claude Code 세션을 다시 시작합니다.

| 옵션 | 뜻 | 기본값 |
| --- | --- | --- |
| `--max-uses N` | 요청 한 번에 허용할 advisor 호출 수 | `1` |
| `--advisor-model NAME` | `advisorModel`이 없을 때 넣을 값 | `fable` |

포트나 폴더를 바꾸려면 환경 변수 `COUCH_PROXY_PORT`, `COUCH_PROXY_MITM_PORT`, `COUCH_PROXY_DIR`, `COUCH_PROXY_SETTINGS`, `COUCH_PROXY_LABEL`을 설정합니다. 이후의 모든 명령도 같은 값으로 실행해야 합니다.

## 운영

`npx couch-skills@latest proxy <명령>`으로 실행합니다. 설치된 CLI를 직접 부르려면 macOS와 Linux는 `~/.claude/skills/couch-proxy/couch-proxy <명령>`, Windows는 `%USERPROFILE%\.claude\skills\couch-proxy\couch-proxy.cmd <명령>`을 씁니다.

| 명령 | 하는 일 |
| --- | --- |
| `status` | 서비스 상태와 settings.json 연결 |
| `health` | 프록시 응답과 현재 max_uses |
| `stats --days 7` | 날짜별 요청·advisor 호출·차단·토큰 |
| `logs` | 오류 로그 |
| `restart` | 서비스 재시작 |

`stats`는 Python 3.8 이상으로 기존 로그와 회전된 로그를 읽습니다. 설치 기록이 없어도 통계를 볼 수 있으며 서비스나 설정을 바꾸지 않습니다. `unk`와 `adv_unk`는 비용을 모른다는 뜻입니다.

## 끄기와 제거

1. `disable`로 새 세션이 프록시를 쓰지 않게 settings.json만 되돌립니다.
2. 열린 Claude Code 세션을 모두 다시 시작합니다.
3. `stop`으로 서비스를 멈춥니다.

프록시를 쓰는 세션이 남아 있을 때 `stop`하면 그 세션은 API에 연결하지 못합니다. 완전히 지우려면 `uninstall`을 실행합니다. `settings.json`이 아직 프록시를 가리키는데 되돌릴 기록이 없으면 `uninstall`은 서비스를 남겨 두고 멈춥니다. `env`에서 `HTTPS_PROXY`를 직접 지운 뒤 다시 실행합니다. 로그, 백업, CA 키는 `~/.claude/advisor-proxy`에 남습니다.

## 기존 설치가 있을 때

다른 이름의 서비스가 이미 8788이나 8789 포트를 쓰고 있으면 setup이 멈춥니다. 기존 서비스를 내린 뒤 다시 실행합니다.
