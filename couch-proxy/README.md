# couch-proxy

Claude Code의 advisor 호출 수를 요청마다 제한하는 로컬 프록시입니다. macOS에서만 동작합니다.

## 동작 방식

```
Claude Code ─HTTPS_PROXY→ mitmdump (127.0.0.1:8789) → advisor 프록시 (127.0.0.1:8788) → api.anthropic.com
```

- mitmdump는 api.anthropic.com의 `POST /v1/messages`만 advisor 프록시로 보냅니다. 다른 요청은 그대로 통과합니다.
- advisor 프록시는 요청의 advisor 도구 정의에 `max_uses`를 넣습니다. 대화 중에 정의가 바뀌면 캐시가 깨지므로 모든 요청에 같은 값을 넣습니다.
- `ANTHROPIC_BASE_URL`을 바꾸지 않습니다. base URL이 api.anthropic.com이 아니면 Claude Code가 Remote Control을 끄기 때문입니다.
- 두 프로그램은 launchd 사용자 서비스(`com.couch-skills.advisor-proxy`, `com.couch-skills.advisor-mitm`)로 로그인할 때 시작되고, 죽으면 다시 뜹니다.

## 설치

```bash
npx couch-skills@latest install couch-proxy && ~/.claude/skills/couch-proxy/couch-proxy setup
```

`setup`은 아래 순서로 진행합니다. 앞 단계에서 막히면 아무것도 바꾸지 않고 멈춥니다.

1. python3(3.8 이상)와 mitmdump를 찾습니다. mitmdump가 없으면 `brew install mitmproxy`를 실행합니다.
2. 포트 8788, 8789가 비어 있는지, `settings.json`에 다른 `HTTPS_PROXY`가 없는지 확인합니다.
3. 프록시 파일을 `~/.claude/advisor-proxy`에 복사하고 launchd 서비스 두 개를 등록합니다. mitmdump가 이 폴더에 이 맥 전용 CA를 만듭니다.
4. mitmdump와 프록시를 거쳐 api.anthropic.com에 실제 요청을 보내고, 요청이 프록시 로그에 남았는지 확인합니다.
5. `~/.claude/settings.json`을 백업하고 `env`에 `HTTPS_PROXY`, `NO_PROXY`, `NODE_EXTRA_CA_CERTS`를 넣습니다. `advisorModel`이 없으면 `fable`을 넣습니다.

끝나면 열려 있는 Claude Code 세션을 다시 시작합니다.

| 옵션 | 뜻 | 기본값 |
| --- | --- | --- |
| `--max-uses N` | 요청 한 번에 허용할 advisor 호출 수 | `1` |
| `--advisor-model NAME` | `advisorModel`이 없을 때 넣을 값 | `fable` |

포트나 폴더를 바꾸려면 환경 변수 `COUCH_PROXY_PORT`, `COUCH_PROXY_MITM_PORT`, `COUCH_PROXY_DIR`, `COUCH_PROXY_SETTINGS`, `COUCH_PROXY_LABEL`을 설정합니다. 이후의 모든 명령도 같은 값으로 실행해야 합니다.

## 운영

```bash
C=~/.claude/skills/couch-proxy/couch-proxy
$C status          # 서비스 상태와 settings.json 연결
$C health          # 프록시 응답과 현재 max_uses
$C stats --days 7  # 날짜별 요청·advisor 호출·차단·토큰
$C logs            # 오류 로그
$C restart
```

`stats`의 `unk`와 `adv_unk`는 비용을 모른다는 뜻이지 0원이 아닙니다.

## 끄기와 제거

```bash
$C disable    # 새 세션이 프록시를 쓰지 않게 settings.json만 되돌림
# 열린 Claude Code 세션을 모두 다시 시작한 뒤
$C stop       # 서비스 중지
```

프록시를 쓰는 세션이 남아 있을 때 `stop`하면 그 세션은 API에 연결하지 못합니다. 완전히 지우려면 `$C uninstall`을 실행합니다. 로그, 백업, CA 키는 `~/.claude/advisor-proxy`에 남기고 지우는 명령을 알려 줍니다.

## 기존 설치가 있을 때

다른 이름의 서비스가 이미 8788이나 8789 포트를 쓰고 있으면 `setup`이 멈춥니다. 기존 서비스를 내리고 plist를 치운 뒤 다시 실행합니다.
