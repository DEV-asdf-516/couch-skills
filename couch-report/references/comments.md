# 보고서 코멘트

`document.output.target` 이 `artifact` 면 export 한 HTML 에 댓글 기능이 들어간다. `file` 출력과 Markdown 에는 없다.

## 게시

1. 첫 게시: `publish_files` → `declare_capabilities` 로 `{"db": {}, "user": {"scopes": ["profile"]}}` 을 선언한다(`base_version` 은 게시 결과의 version). 이미 다른 선언이 있으면 `read_declaration` 으로 읽어 합친다.
2. `<dir>/.couch-report/artifact.json` 에 `{"slug": …, "url": …}` 을 쓴다.
3. 다시 게시할 때 선언은 유지된다. 댓글이 없던 기존 artifact 에 처음 넣을 때는 선언을 먼저 하고 게시한다.
4. `db_list comments` 가 오류 없이 답하면 선언된 것이다. `not_declared` 면 선언을 먼저 복구한다. 공개 페이지는 `get_artifact` 로 현재 버전과 제목, 공유 범위를 확인한다. `artifact_title` 을 요구하면 실제 제목을 넣고, 본인 전용 페이지에는 `shared_live` 를 보내지 않는다. 권한을 넓혀야 하거나 게시가 거부되면 막힌 단계를 알리고 멈춘다. 충돌 시 최신 버전을 먼저 확인한다.

공유받은 사람은 Contributor 이상이어야 코멘트를 쓸 수 있고, 그보다 낮으면 읽기만 된다. 공유 설정은 사용자가 페이지에서 바꾼다.

## "보고서 코멘트 반영해"

1. `../../couch-comments/README.md` 의 "Claude 가 반영할 때" 절차로 열린 코멘트를 읽는다.
2. `anchor` 는 report.json 안의 위치다. `<묶음>/<id>` 이고 뒤에 필드나 행이 붙는다.
   - `findings/<id>`, `actions/<id>/do|effect|conditions|status`, `tables/<id>`, `tables/<id>/rows/<행 id>`, `charts/<id>`, `diagrams/<id>`, `sections/<id>`, `subsections/<id>`, `sources/<id>`, `document/name|meta`
   - `actions/<id>/do` 에는 `target`·`obtains`·`decides`·`when`·`then` 문장도 함께 보인다.
   - `summaryRefs/<ref>`, `recommendationRefs/<조치 id>`: 요약·권장 목록의 항목. 문장은 가리키는 항목에서 온다.
   - `quote` 는 코멘트를 남길 때 보이던 글이다. 지금 글과 다르면 그 뒤 바뀐 것이다.
3. 보고서를 어떻게 바꾸라는 지시가 분명한 코멘트만 report.json 의 그 항목을 고치고 SKILL.md 4단계부터 다시 한다. 질문, 현황 문의, 결정이나 의견 제시는 답글로만 답하고 열어 두며, 사용자가 반영하라고 할 때까지 보고서에 넣지 않는다. 무엇을 바꿀지 애매하면 고치지 말고 답글로 묻는다. id 는 바꾸지 않는다. 바꾸면 코멘트가 "지금 보고서에 없는 내용"으로 밀려난다.
4. 사실·수치·조건을 바꾸라는 코멘트는 근거를 확인한다. 근거가 없으면 고치지 말고 답글로 묻는다.
5. 고친 코멘트는 같은 slug 로 다시 게시한 뒤에 답글과 해결 표시를 쓴다. 답글만 단 코멘트는 해결 표시하지 않는다.
