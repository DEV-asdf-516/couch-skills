---
name: couch-report
description: 남에게 건네는 문서(분석 보고서, 비용 검토, 조사 결과, 새로 쓰거나 고치는 기존 Markdown·HTML 문서)를 report.json 으로 쓰고, 로컬 검사를 통과한 고정 렌더러 출력만 전달한다. 사용자가 보고서·리포트·분석 문서 작성이나 교정을 말하거나 /couch-report 를 부를 때, "보고서 코멘트 반영해" 라고 할 때 쓴다.
trigger: /couch-report
---

# couch-report

보고서 내용을 `report.json` 에 사실·조치·참조로 적으면 스크립트가 규칙 검사, 의미 보존 비교, 고정 렌더링, 브라우저 렌더 검사를 하고 `out/` 에 파일을 쓴다. 대화 답변, 소설, 광고 문구, UI 화면에는 쓰지 않는다.

판정은 `scripts/cli.mjs` 가 한다. Claude 는 `report.json` 만 쓰고 HTML·CSS 는 쓰지 않는다. 아래에서 `S` = `node <이 폴더>/scripts/cli.mjs` 이다. 종료 코드는 0 통과, 1 규칙 위반, 2 입력 오류·실행 실패·검사 미완료다.

## 쓰기

1. `S init <dir>`. 기존 문서를 고치면 `S init <dir> --from <md|html>` 로 초안을 만든다. 원본 진단만 할 때는 `S audit <file>`(원본은 바뀌지 않는다).
2. `<dir>/report.json` 을 쓴다. 문장에 숫자·대상 이름을 직접 쓰지 않고 `{m:id}`·`{c:id}`·`{e:id}` 로 참조한다. 형식이 확실하지 않을 때만 `references/input.md` 를 읽는다.
3. 넣을 내용을 다 고른 뒤, 고치기 전에 `S freeze <dir>/report.json` 을 한 번 한다. 이후 수치·부호·조건·확실성은 이 기준과 비교된다. 내용을 다시 골라야 할 때만 `--reselect`.
4. `S fix <dir>/report.json`. 안전한 기계적 수정만 적용한 뒤 lint 결과 전체를 출력한다(종료 코드도 lint 와 같다). 출력은 `file <파일>` 줄 아래 `<규칙ID> <줄>:<칸> <메시지> [필드]` 줄이고, 요약 줄 앞의 `fix: applied <N> edit(s): <포인터...> reverted <M>` 가 바뀐 필드를 알려 준다. 읽기만 하는 검사는 `S lint`.
   - 남은 줄은 그 필드만 다시 쓴다. 뜻이 불분명한 줄만 `S explain <규칙ID>` 로 읽는다.
   - `run freeze` → 3단계.
   - 사실·수치를 바꿔야만 통과하면 바꾸지 말고 사용자에게 묻는다.
   - `fix: ok` 가 나올 때까지 반복한다.
5. `S export <dir>/report.json`. 실패 줄은 4단계처럼 고친다. `render check incomplete` 는 통과가 아니다 → `references/setup.md`.

## 전달

- `out/<이름>.html`(또는 `.md`) 경로를 `publish_files` 나 `SendUserFile` 로 그대로 보낸다. 보고서 HTML 을 `publish_version` content 에 붙여 넣거나 손으로 고치지 않는다.
- export 뒤 `report.json` 을 고쳤으면 4단계부터 다시 한다. 훅이 전달을 막으면 출력된 진단대로 고친다.
- `target` 이 `artifact` 인 HTML 에는 문단·표·차트마다 다는 댓글 기능이 들어 있다. 이 HTML 을 게시할 때와 "보고서 코멘트 반영해" 를 받았을 때 `references/comments.md` 를 읽는다.

## 설치

처음 쓰거나 `S doctor` 가 `missing` 줄을 출력하면 `references/setup.md` 를 읽는다.
