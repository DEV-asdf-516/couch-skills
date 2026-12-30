# couch-skills

[![npm](https://img.shields.io/npm/v/couch-skills)](https://www.npmjs.com/package/couch-skills)

Claude Code에서 쓰는 개인 스킬 모음입니다. 폰으로 하는 코드 리뷰, 보고서 작성, 한국어 문장 검사, 대화 내보내기, ChatGPT 리뷰 반복, advisor 호출 제한을 다룹니다.

| 스킬 | 하는 일 | 필요한 것 |
| --- | --- | --- |
| [couch-review](couch-review/SKILL.md) | 커밋 전 변경을 비공개 claude.ai 페이지로 올립니다. 폰에서 줄마다 코멘트를 남기고 반영을 요청하면 코드를 고쳐 같은 URL로 다시 올립니다. | Node.js, Git, claude.ai Artifact 도구 |
| [couch-report](couch-report/SKILL.md) | `report.json`에 적은 내용을 검사한 뒤 HTML, Markdown 또는 PDF 보고서로 내보냅니다. 수치와 조건이 바뀌었는지, 화면이 제대로 그려지는지도 검사합니다. | Node.js 24 이상, npm, 렌더 검사용 Chromium |
| [couch-prose](couch-prose/SKILL.md) | 메일, 메신저, 공지, PR 설명에 쓸 한국어 글을 쓰고, 어색한 표현이 남았는지 검사합니다. | Node.js |
| [couch-handover](couch-handover/README.md) | Claude Code, Codex, Antigravity의 로컬 대화 기록을 파일 하나로, 또는 토큰 수에 맞춰 여러 파일로 나누어 내보냅니다. 다른 LLM 세션에 첨부해 대화를 이어 갈 수 있습니다. | macOS 또는 Linux |
| [couch-toss](couch-toss/README.md) | 변경을 ChatGPT 프로젝트에 보내 리뷰받고, 지적 검증·수정·테스트·재리뷰를 끝날 때까지 반복합니다. **[OpenAI 약관 위험](#couch-toss를-쓰기-전에)이 있습니다.** | macOS 또는 Linux, Git, Claude in Chrome, `Extra High`를 쓸 수 있는 ChatGPT 요금제 |
| [couch-proxy](couch-proxy/README.md) | advisor 호출 수를 요청마다 제한하는 로컬 프록시를 명령 하나로 설치하고 운영합니다. Remote Control은 그대로 쓸 수 있습니다. | macOS, Linux(systemd) 또는 Windows, Python 3.8 이상, mitmproxy(없으면 자동 설치) |

[couch-comments](couch-comments/README.md)는 couch-review와 couch-report 페이지가 함께 쓰는 댓글 모듈입니다. 스킬로 등록하지 않습니다.

## 설치

macOS 또는 Linux와 Node.js 24 이상이 필요합니다. Windows에서는 couch-proxy, couch-review, couch-report, couch-prose만 설치합니다.

```bash
npx couch-skills@latest install
```

일부만 설치하려면 이름을 적습니다.

```bash
npx couch-skills@latest install couch-review couch-prose
```

couch-proxy는 아래 명령 하나로 설치와 설정이 끝납니다. Windows에서도 같은 명령을 씁니다. 이 명령은 `~/.claude/settings.json`을 고치고 로그인할 때 시작되는 서비스를 등록합니다.

```bash
npx couch-skills@latest proxy setup
```

스킬은 `~/.claude/couch-skills`에 복사되고 `~/.claude/skills`에 링크로 연결됩니다. couch-report를 설치할 때는 렌더 검사용 Chromium(약 100MB)도 내려받습니다. 같은 이름의 스킬이 이미 있으면 아무것도 바꾸지 않고 멈춥니다.

업데이트할 때도 같은 명령을 실행합니다. `~/.claude/couch-skills`는 새 버전으로 통째로 교체되므로 이 폴더 안의 파일을 직접 고치지 마세요.

`couch-handover binary package ... is not installed`나 `couch-toss binary package ... is not installed` 오류가 나오면 npx가 바이너리를 받지 못한 설치를 캐시에 남긴 상태일 수 있습니다. 새 캐시 폴더로 다시 설치합니다.

```bash
npx --cache "$(mktemp -d)" couch-skills@latest install
```

검사를 통과하지 않은 보고서의 게시를 막는 훅은 선택 사항입니다. 설치 명령과 적용 범위는 [설치 문서](couch-report/references/setup.md)에 있습니다.

### 삭제

couch-report 훅을 설치했다면 훅부터 지웁니다.

```bash
node ~/.claude/couch-skills/couch-report/scripts/cli.mjs uninstall --settings ~/.claude/settings.json
```

couch-proxy를 설정했다면 settings.json 연결과 서비스를 먼저 지웁니다.

```bash
npx couch-skills@latest proxy uninstall
```

그다음 링크와 폴더를 지웁니다. 설치하지 않은 스킬은 목록에서 뺍니다.

```bash
rm ~/.claude/skills/couch-{review,report,prose,handover,toss,proxy}
rm -r ~/.claude/couch-skills
```

couch-toss의 약관 동의 기록은 `~/.claude/couch-toss`에, 리뷰 기록은 각 저장소의 `.git/couch-toss`에 남습니다. couch-proxy의 로그, 백업, CA 키는 `~/.claude/advisor-proxy`에 남습니다. 필요 없으면 따로 지웁니다.

### couch-toss를 쓰기 전에

couch-toss는 브라우저에서 ChatGPT를 조작하고 답을 자동으로 복사합니다. OpenAI 이용약관은 출력의 자동 추출을 금지하므로 ChatGPT 계정이 제한되거나 해지될 수 있고, 그 위험은 사용하는 사람이 집니다. 설치만으로는 아무것도 전송하지 않으며 Claude 설정도 바꾸지 않습니다. 첫 전송 전에 컴퓨터마다 이 위험을 받아들일지 묻습니다.

Claude in Chrome 확장과, `GPT-6.3 Astra`의 `Extra High`를 고를 수 있는 ChatGPT 요금제가 필요합니다. 설정과 한도는 [couch-toss 문서](couch-toss/README.md)에 있습니다.

## 저장소에서 설치

스킬을 고치면서 쓰려면 저장소를 받아 링크로 연결합니다.

```bash
git clone https://github.com/DEV-asdf-516/couch-skills.git
cd couch-skills
mkdir -p ~/.claude/skills

ln -s "$PWD/couch-review" ~/.claude/skills/couch-review
ln -s "$PWD/couch-report" ~/.claude/skills/couch-report
ln -s "$PWD/couch-prose" ~/.claude/skills/couch-prose
ln -s "$PWD/couch-handover" ~/.claude/skills/couch-handover
ln -s "$PWD/couch-toss" ~/.claude/skills/couch-toss
ln -s "$PWD/couch-proxy" ~/.claude/skills/couch-proxy
```

스킬 폴더만 따로 복사하면 동작하지 않을 수 있습니다. couch-review는 `couch-comments`를, couch-report는 `couch-comments`와 `couch-prose`를 상대 경로로 읽습니다.

couch-review와 couch-prose는 링크만 연결하면 됩니다. couch-proxy는 링크를 연결한 뒤 `node couch-proxy/cli.mjs setup`을 실행합니다. 나머지 스킬은 저장소 루트에서 아래 명령을 더 실행합니다.

### couch-report

```bash
npm --prefix couch-report ci
node couch-report/node_modules/playwright-core/cli.js install chromium-headless-shell
node couch-report/scripts/cli.mjs doctor
```

마지막 줄에 `doctor: ok`가 나오면 준비가 끝난 것입니다. `missing` 줄이 나오면 함께 출력된 명령을 실행합니다.

### couch-handover, couch-toss

둘 다 Rust가 필요합니다. 쓸 스킬의 명령만 실행합니다. 스킬은 `~/.claude/skills/<이름>/bin/<이름>` 에 실행 파일이 있으면 그 파일을 우선 사용합니다. 이 경로에 별도 복사본이 있다면 PATH의 실행 파일과 버전이 같은지 `--version` 으로 확인합니다.

```bash
cargo install --locked --path couch-handover
cargo install --locked --path couch-toss
```

## 사용법

Claude Code에서 스킬 이름을 부르거나 할 일을 말합니다.

| 할 일 | 입력 예 |
| --- | --- |
| 로컬 변경을 리뷰 페이지로 올리기 | `/couch-review` |
| 리뷰 페이지의 코멘트를 코드에 반영하기 | `코멘트 반영해` |
| 보고서 쓰기 | `/couch-report 지난달 API 비용 분석 보고서 써 줘` |
| 보고서 페이지의 코멘트 반영하기 | `보고서 코멘트 반영해` |
| 인쇄용 PDF 만들기 | `/couch-report 이 문서를 A4 PDF로 내보내 줘` |
| 공지 쓰기 | `/couch-prose 금요일 서버 점검 공지 써 줘` |
| 현재 대화의 최근 20턴 내보내기 | `/couch-handover 최근 20턴` |
| 현재 대화를 5만 토큰 이하 파일로 나누어 내보내기 | `/couch-handover 5만 토큰씩 나눠 줘` |
| 변경을 ChatGPT에 리뷰받고 지적 고치기 | `/couch-toss chatgpt` |
| advisor 프록시 상태와 사용량 보기 | `/couch-proxy 상태랑 이번 주 통계 보여 줘` |

couch-prose와 couch-handover는 터미널에서도 실행할 수 있습니다. npm으로 설치했을 때의 경로입니다.

```bash
node ~/.claude/skills/couch-prose/check.mjs notice.md
~/.claude/skills/couch-handover/bin/couch-handover list
```

- `check.mjs`는 규칙에 걸린 줄 번호와 표현을 출력하고, 그 아래에 규칙 설명을 붙입니다.
- `couch-handover list`는 최근 20개 세션과 나머지 개수를 보여 줍니다. 전부 보려면 `--all`, 개수를 정하려면 `--limit <N>`을 붙입니다.

## 공유하기 전에

- couch-review는 커밋 전 코드를 claude.ai에 올립니다. 게시 전에 비밀값 후보를 찾아 주지만 모두 찾는다고 보장하지 않습니다.
- couch-handover가 만든 파일에는 대화 원문이 들어 있습니다. API 키와 토큰 같은 정해진 형태만 가리므로 남에게 주기 전에 내용을 확인해야 합니다.
- couch-toss는 리뷰 범위의 변경과 리뷰어가 요청한 파일을 ChatGPT 프로젝트로 보냅니다. 비밀값을 찾으면 멈추지만, 짧거나 특이하게 적힌 값은 놓칠 수 있습니다.
- couch-proxy는 api.anthropic.com으로 가는 요청을 로컬에서 복호화해 중계합니다. 이 컴퓨터에서 만든 CA 키가 `~/.claude/advisor-proxy/mitm`에 있으니 이 폴더를 남에게 넘기지 않습니다. 로그에는 요청 내용 없이 횟수, 상태 코드, 시간, 토큰 수만 남습니다.

## 개발

저장소 루트에서 실행합니다.

```bash
npm test
node --test couch-prose/tests/*.test.mjs
python3 -I couch-proxy/tests/test_usage.py
npm --prefix couch-report test
cargo test --locked --manifest-path couch-handover/Cargo.toml
cargo test --locked --manifest-path couch-toss/Cargo.toml
```

### 변경할 파일 찾기

| 변경 대상 | 수정 위치 |
| --- | --- |
| 문체 검사 | `couch-prose/rules.json`에 문구와 패턴을 두고 `analyze.mjs`에서 문장을 검사합니다. `check.mjs`는 CLI 입출력을 담당합니다. |
| 보고서 규칙 | `couch-report/rules/rules.json`의 `groups` 순서로 `rules/groups/*.json`을 읽습니다. 실행 코드는 `scripts/lib/registry.mjs`에서 연결합니다. 규칙 예시의 공통 입력은 `rules/example-report.json`입니다. |
| 문서 해석 | `couch-report/scripts/lib/document/`는 Markdown·HTML·CSS를 해석합니다. `report/`는 보고서 JSON 위치, 문장과 참조를 처리합니다. |
| 리뷰와 댓글 | `couch-review/scripts/ui/`에서 화면 기능을 고칩니다. 두 스킬에서 공통으로 사용하는 댓글 코드는 `couch-comments/`에 있습니다. |
| 프록시 | `couch-proxy/lib/settings.mjs`에서 설정 복구를, `lib/services/`에서 운영체제별 실행을 관리합니다. Python의 `couch_usage.py`가 응답별 사용량을 기록할 값을 만들고 `couch_stats.py`가 로그를 집계합니다. |
| 대화 내보내기 | `couch-handover/src/resolver/`에서 원본을 찾습니다. `src/adapters/<공급자>/`에서 레코드를 읽고 대화 순서를 복원한 뒤 이벤트로 변환합니다. |
| 리뷰 실행 | `couch-toss/src/run.rs`에서 단계를 결정합니다. `run/`에 턴·라운드·요청·승인·저장을 나눴습니다. `protocol/`은 메시지 형식과 검증, `store/`는 디스크 기록과 잠금을 담당합니다. 리뷰어 지시문은 `agents/reviewer.txt`에 있습니다. |
| 사용량 감사 | `tools/token-audit/scan-logs.mjs`가 집계를 조율합니다. 명령 분석은 `cli-calls.mjs`, 로그 읽기는 `log-entries.mjs`, 결과 출력은 `log-report.mjs`에서 고칩니다. |

보고서 규칙을 코드에서 가져올 때는 `couch-report/scripts/lib/rules.mjs`의 `loadRules()`를 사용합니다. 공용 문체나 보고서 규칙을 고쳤으면 `node couch-report/scripts/rules-doc.mjs`로 규칙 문서를 다시 만든 뒤 두 스킬의 테스트를 실행합니다. 공용 댓글을 고쳤으면 루트 테스트와 couch-report 테스트를 실행합니다.

### 토큰 감사

토큰 사용 감사 결과는 [docs/token-audit.md](docs/token-audit.md)에, 변경 전후 비교는 [docs/token-benchmark.md](docs/token-benchmark.md)에, 완료 기준별 판정은 [docs/token-acceptance.md](docs/token-acceptance.md)에 있습니다. 아래 계측 도구는 네트워크와 LLM을 호출하지 않습니다.

```bash
node tools/token-audit/scan-logs.mjs --since 2026-12-01
node tools/token-audit/scan-toss.mjs
node tools/token-audit/bench.mjs --base <변경 전 트리> --head . --repeat 3
```

- `scan-logs.mjs`는 `~/.claude/projects`의 로컬 세션 로그를 스킬별로 집계하고 숫자만 출력합니다.
- `scan-toss.mjs`는 couch-toss 브라우저 자식을 설정과 첫 요청의 캐시 상태로 나누고, VERIFY_FINDINGS 턴의 원장 읽기와 요청 수를 셉니다.
- `bench.mjs`는 합성 입력으로 두 트리의 CLI 입출력 크기, 호출 수, 결과 동등성, 실행 시간을 비교합니다.

couch-handover와 couch-toss까지 비교하는 전체 명령은 [docs/token-benchmark.md](docs/token-benchmark.md)에 있습니다.

### 배포

`v`로 시작하는 태그를 push하면 [release.yml](.github/workflows/release.yml)이 바이너리를 빌드하고 npm에 배포합니다. 태그는 `package.json`의 `version`과 같아야 합니다. 이미 배포된 버전은 건너뜁니다.

토큰 없이 npm Trusted Publishing으로 인증합니다. 패키지 9개(`couch-skills`와 `couch-handover-<플랫폼>`, `couch-toss-<플랫폼>` 각 4개)의 npm 설정에 각각 아래 값을 등록합니다. 등록한 뒤 2일 안에 첫 배포에 성공하지 않으면 설정이 만료됩니다.

| 항목 | 값 |
| --- | --- |
| Organization or user | `DEV-asdf-516` |
| Repository | `couch-skills` |
| Workflow filename | `release.yml` |
| Environment name | `npm` |
| Allowed actions | `npm publish`도 선택 |

웹 화면 대신 `npm trust`로 한 번에 등록할 수도 있습니다. npm에 로그인한 터미널에서 실행합니다. 패키지가 npm에 있어야 등록됩니다.

```bash
for s in couch-handover couch-toss; do for p in darwin-arm64 darwin-x64 linux-arm64 linux-x64; do
  npm trust github "$s-$p" --file release.yml --repo DEV-asdf-516/couch-skills --env npm --allow-publish --allow-stage-publish -y
done; done
npm trust list couch-toss-darwin-arm64
```

#### 버전 올리기

couch-handover나 couch-toss 코드를 고쳤으면 그 스킬의 `Cargo.toml` 버전과 `package.json`에서 그 스킬의 `optionalDependencies` 버전을 함께 올립니다. couch-toss 바이너리에는 couch-handover 코드도 들어가므로 couch-handover를 고쳤으면 couch-toss 버전도 올립니다. 올리지 않으면 이미 배포된 바이너리를 그대로 씁니다.

#### npm에 없는 패키지의 첫 배포

새 스킬이나 플랫폼을 추가할 때처럼 npm에 아직 없는 패키지는 첫 버전을 직접 올립니다.

1. Actions에서 release 워크플로를 수동 실행합니다. 배포 없이 바이너리만 빌드합니다.
2. 빌드된 바이너리를 내려받아 `npm/platform-package.mjs`로 패키지 폴더를 만듭니다.
3. 패키지 폴더를 `npm publish`로 올립니다.

#### 배포가 실패했을 때

1. `npm view <패키지>@<버전> version`으로 이미 올라간 버전이 모두 보이는지 확인합니다. 방금 올라간 버전은 1~3분 뒤에 보입니다.
2. Actions에서 실패한 작업만 다시 실행합니다. 올라간 버전이 보이기 전에 실행하면 같은 버전을 다시 올리려다 403으로 멈춥니다.

## 라이선스

[MIT](LICENSE)
