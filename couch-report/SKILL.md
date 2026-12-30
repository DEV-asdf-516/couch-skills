---
name: couch-report
description: 남에게 건네는 문서(분석 보고서, 비용 검토, 조사 결과, 새로 쓰거나 고치는 기존 Markdown·HTML 문서)를 report.json 으로 쓰고, 로컬 검사를 통과한 고정 렌더러 출력만 전달한다. 사용자가 보고서·리포트·분석 문서 작성이나 교정을 말하거나 /couch-report 를 부를 때, "보고서 코멘트 반영해" 라고 할 때 쓴다.
trigger: /couch-report
---

# couch-report

보고서 내용을 `report.json` 에 사실·조치·참조로 적으면 스크립트가 규칙 검사, 의미 보존 비교, 고정 렌더링, 브라우저 렌더 검사를 하고 `out/` 에 파일을 쓴다. 대화 답변, 소설, 광고 문구, UI 화면에는 쓰지 않는다.

판정은 `scripts/cli.mjs` 가 한다. Claude 는 `report.json` 만 쓰고 HTML·CSS 는 쓰지 않는다. 아래 `S` 는 문서용 약칭이다. 매번 `node "$HOME/.claude/skills/couch-report/scripts/cli.mjs" fix "작업 폴더/report.json"` 처럼 경로와 인자를 나눠 쓴다. zsh 에서 명령 전체를 `$S` 로 실행하지 않는다. 뒤 명령이나 파이프가 오류를 가리지 않게 종료 코드를 확인한다. 종료 코드는 0 통과, 1 규칙 위반, 2 입력 오류·실행 실패·검사 미완료다.

## 쓰기

1. `S init <dir>`. 기존 문서를 고치면 `S init <dir> --from <md|html>` 로 초안을 만든다. 원본 진단만 할 때는 `S audit <file>`(원본은 바뀌지 않는다).
2. `<dir>/report.json` 을 쓴다. 문장에 숫자·대상 이름을 직접 쓰지 않고 `{m:id}`·`{c:id}`·`{e:id}` 로 참조한다. 출처에는 `file` 또는 `url`, 지표에는 기간과 대상 ID가 필요하다. 모델명·버전처럼 숫자가 든 명칭은 `entities` 로 등록한다. 형식은 `references/input.md` 를 따른다.
   - 목적에 맞는 항목만 쓴다. 절차서는 문단과 번호 목록, 긴 설명은 `text` 열을 쓴다. 수치가 없으면 지표를 지어내지 않는다.
   - `document.output.formats` 는 요청에 따라 `["html"]`, `["md"]`, `["pdf"]` 또는 조합으로 둔다. 아티팩트에 올릴 때는 `html` 과 `target: "artifact"` 를 지정한다. PDF 추가 요청도 같은 문서에서 처리한다.
3. 넣을 내용을 다 고른 뒤, 고치기 전에 `S freeze <dir>/report.json` 을 한 번 한다. 이후 수치·부호·조건·확실성은 이 기준과 비교된다. 사용자가 근거를 바꾸거나 내용을 다시 골랐을 때만 `--reselect`. 검사에 걸린 표현을 고치려고 기준을 바꾸지 않는다.
4. `S fix <dir>/report.json`. 안전한 기계적 수정만 적용한 뒤 lint 결과 전체를 출력한다(종료 코드도 lint 와 같다). 출력은 `file <파일>` 줄 아래 `<규칙ID> <줄>:<칸> <메시지> [필드]` 줄이고, 요약 줄 앞의 `fix: applied <N> edit(s): <포인터...> reverted <M>` 가 바뀐 필드를 알려 준다. 읽기만 하는 검사는 `S lint`.
   - 남은 줄은 그 필드만 다시 쓴다. 뜻이 불분명한 줄만 `S explain <규칙ID>` 로 읽는다.
   - `run freeze` → 3단계.
   - 사실·수치를 바꿔야만 통과하면 바꾸지 말고 사용자에게 묻는다.
   - `fix: ok` 가 나올 때까지 반복한다.
5. `S export <dir>/report.json`. 실패 줄은 4단계처럼 고친다. `render check incomplete` 는 통과가 아니다 → `references/setup.md`.

## 전달

- `export: ok` 뒤 이번 실행의 `output:` 줄에 있는 실제 경로만 보낸다. `build` 는 미리보기다. HTML 게시는 `publish_files`, 파일과 PDF 전달은 `SendUserFile` 로 한다. HTML에 포함된 원본 그림은 따로 첨부하지 않는다. 보고서 HTML 을 `publish_version` content 에 붙여 넣거나 손으로 고치지 않는다.
- export 뒤 `report.json` 을 고쳤으면 4단계부터 다시 한다. 훅이 전달을 막으면 원인을 고치고 재검사한다. 첨부 권한이 없으면 해당 폴더 접근을 요청한다. 다른 경로로 복사하거나 훅을 끄지 않는다.
- `target` 이 `artifact` 인 HTML 에는 문단·표·차트마다 다는 댓글 기능이 들어 있다. 이 HTML 을 게시할 때와 "보고서 코멘트 반영해" 를 받았을 때 `references/comments.md` 를 읽는다.

## 설치

처음 쓰거나 `S doctor` 가 `missing` 줄을 출력하면 `references/setup.md` 를 읽는다.
