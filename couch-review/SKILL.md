---
name: couch-review
description: 커밋 전 로컬 변경(작업 트리 diff + 새 파일)을 폰에서 한 줄씩 읽고 줄마다 코멘트를 남기는 비공개 claude.ai 리뷰 페이지(Artifact)로 올리고, 코멘트를 반영해 같은 URL 로 다시 올린다. 사용자가 "로컬 리뷰", "폰으로 리뷰", "집에서 코드리뷰", "diff 아티팩트/페이지", "리뷰 페이지 갱신", "코멘트 반영해" 를 말하거나 /couch-review 를 부를 때 쓴다. 커밋·push·PR 은 하지 않는다.
trigger: /couch-review
---

# couch-review

로컬 변경을 폰에서 읽고 줄마다 코멘트를 다는 페이지다. 코멘트는 페이지 db 의 `comments` 에 쌓이고, Claude 는 사용자가 "코멘트 반영해" 라고 할 때 읽는다.

결정적인 일은 `scripts/sync.mjs` 가 한다. Claude 는 스크립트가 출력한 대로 MCP 도구(`db_query`·`db_write`·`publish_files`)만 부른다. 아래에서 `S` = `node <이 폴더>/scripts/sync.mjs <repo> [--scope <이름>]` 이다.

claude-artifacts 도구를 처음 부르기 전에 `ToolSearch` 를 한 번만 불러 `select:` 로 `db_query`·`db_write`·`db_list`·`list_files`·`publish_files` 를 한꺼번에 불러온다.

상태는 `<git-dir>/couch-review/`(범위 페이지는 `scopes/<이름>/`)에 둔다. `url.txt`(페이지 URL), `artifact.json`(`slug`·마지막 게시 `version`), `last-build.json`(지난 빌드 파일 해시), `latest-snap.txt`·`snaps/`(코멘트 줄 번호 기준), `secrets-ack.json`(확인한 비밀값 후보). 삭제 명령은 쓰지 않고, 오래된 `snaps/` 정리가 필요하면 rm 명령을 사용자에게 준다.

## 올리기 / 다시 올리기

`url.txt` 가 있는 저장소에서 코드를 고친 턴에는 묻지 않고 그 턴 안에 다시 올린다. 범위 페이지가 여럿인데 사용자가 이름을 말하지 않으면 어느 것인지 묻는다.

1. `S plan`
   - `nothing to do` → 끝. 게시하지 않는다.
   - `page UI changed` → 코드는 그대로고 템플릿이나 댓글 모듈만 바뀌었다. 2를 건너뛰고 3으로 간다.
   - `db_query comments where: …` 줄마다 그 `where` 로 `db_query` 를 부른다. 결과 문서마다 `id version side line path` 한 줄을 만들어 `printf '…' | S remap` 에 넣는다.
   - `no last-build.json: first build` → 첫 빌드다. remap 없이 3으로 간다.
   - `no last-build.json: query all comments` → `db_list comments`(limit 1000)로 전부 읽고 같은 방법으로 remap.
   - `changed N:` 줄은 앞 20개 경로만 보이고 나머지는 `(+K more)` 로 줄인다. `db_query` 줄은 모든 경로를 담는다.
2. remap 이 `db_write ops: […]` 를 출력하면 그 배열을 그대로 `db_write` 로 보낸다. 버전 충돌이면 1부터 다시.
3. `S build`
   - `publish: skip` → 끝.
   - `secret candidates: N (new M)` 아래의 새 후보만 본다. 실제 키·비밀번호·토큰이면 게시하지 말고 알린다. 가짜 값이면 게시 뒤 `S ack`.
   - `env files changed` 가 있으면 그 파일을 열어 값이 비었는지 본다.
4. 출력된 `publish_files:` 줄 그대로 게시한다. 결과 version 으로 `S published <version>`. 충돌이면 응답의 live version 으로 다시 게시한다.
5. 첫 게시: `publish_files`(icon `code`, title `<repo> 로컬 리뷰`)로 만들고, 이어서 `declare_capabilities` 로 `{"db": {}}` 를 선언한다(`base_version` 은 게시 결과의 version). 게시만으로는 db 가 생기지 않아 페이지가 코멘트를 저장하지 못한다. URL 을 `url.txt` 에, `{"slug": …}` 를 `artifact.json` 에 쓴 뒤 `S published <선언 결과 version>`. `db_list comments` 가 `not_declared` 를 돌려주지 않는지 한 번 확인한다.

범위 페이지 첫 빌드는 `node <이 폴더>/scripts/build.mjs <repo> --scope <이름> -- <경로...>` 로 경로를 정한다(`paths.json` 에 남는다).

## 링크

`S link <path> [n<줄>|o<줄>]` 가 `<url>#f<id>-n42` 형식 링크를 출력한다(n 새 쪽, o 삭제된 줄).

## "코멘트 반영해"

1. `db_query comments where [{field:"done", op:"==", value:false}]`. 문서의 `path`·`side`·`line`·`code`·`body` 를 읽고, `replies` 는 순서대로 읽는다. 마지막 답글이 `by: "나"` 면 그것이 이번 요청이다.
2. 코멘트는 리뷰 의견이고, 고칠 때는 저장소 CLAUDE.md·컨벤션을 따른다. 무엇을 바꿀지 애매하면 고치지 말고 질문으로 모은다.
3. `date -u +%Y-%m-%dT%H:%M:%SZ` 를 한 번 불러 이번 반영의 모든 `at`·`doneAt` 에 같은 값을 쓴다. 답글은 `replyMap` 에 키 하나로 더한다. `update` 가 중첩 객체를 병합하므로 기존 답글(`replies` 배열·`replyMap`)은 보내지 않는다. 키는 `c` + 시각 숫자(예: `c20261208T053633Z`).
   - 고친 코멘트: `update` `{done: true, doneAt, replyMap: {"c…": {by: "Claude", body, at}}}`(`ifVersion` 은 읽은 version).
   - 질문: `{replyMap: {…}}` 만 쓰고 열어 둔다.
   - 사용자가 다시 열지 않은 해결된 코멘트에 후속 보고: `{replyMap: {…}}` 만 쓰고 `done`·`doneAt` 은 그대로 둔다.
4. 위 "다시 올리기"를 한다.
5. 답변에 코멘트마다 고친 내용 한 줄과 `S link` 링크를 적고, 못 고친 것과 질문은 따로 적는다.

## 페이지를 고칠 때

`scripts/template.html`·`build.mjs` 를 바꿀 때만 `references/page.md` 를 읽는다.
