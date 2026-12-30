# report.json 쓰는 법

스키마는 `schemas/report.schema.json` 이고 모든 단계에서 모르는 필드는 오류다. HTML, CSS, 클래스 이름은 어느 필드에도 넣지 않는다.

## 출력과 출처

- `document.output.formats` 에 `html`, `md`, `pdf` 중 필요한 형식을 넣는다. `{"formats":["html","pdf"],"target":"artifact","theme":"light"}` 는 댓글을 쓸 수 있는 HTML과 인쇄용 A4 PDF를 만든다. PDF는 같은 본문의 인쇄 스타일로 생성하며 복사 버튼과 댓글 UI는 넣지 않는다. 내보낸 파일은 `export` 의 `output:` 줄에서 확인한다.
- `sources` 에는 `id`, `title` 과 `url` 또는 `file` 이 필요하다. `locator` 는 출처의 위치만 설명한다. 전달할 자료에는 받는 사람이 열 수 있는 주소를 쓴다. 가짜 주소를 만들지 않는다.
- `sections[].title` 이 ‘출처’, ‘참고’, ‘근거’로 시작하면 출처 절로 해석된다. 일반 절은 그 절의 주제를 제목으로 쓴다.

## 문장

- 문장 하나가 문자열 하나다. 여러 문장은 배열 원소로 나눈다(`conditions` 등).
- 숫자와 등록한 대상 이름은 문장에 직접 쓰지 않고 참조한다: `{m:id}` 지표, `{c:id}` 계산, `{e:id}` 대상, `{l:id}` 출처 링크, `{q:id}` 인용. 버전(v2)이나 기기명(M2I) 같은 명칭은 `entities` 에 등록하고 `{e:id}` 를 쓴다. 중괄호 글자는 `{{`·`}}`.
- 참조 바로 뒤 조사는 렌더러가 받침을 보고 고른다. `{e:id}은(는)`·`이(가)`·`을(를)`·`과(와)`·`(으)로` 로 쓰거나 아무 쪽으로 써도 된다(`{m:m1}으로` → `180ms로`). 뒤에 바로 글자가 붙으면(`{m:m1}이상`) 조사로 보지 않는다. 영문 이름의 읽기가 규칙과 다르면 대상에 `reading`(한글 읽기, 예: `Bot` → `"봇"`)을 둔다.
- 명사형으로 끝낸다(합니다체·해요체 금지). 작성자가 한 일이 아니라 분석 대상의 상태를 쓴다.

## 객체

- `entities`: `kind` 는 name, identifier(인라인 code), command(사용자가 입력하는 명령). command 참조가 항목·표 셀·조치 `items` 의 맨 끝에 오면 코드 블록으로 나오고 그 밖의 자리에서는 인라인 code 다. artifact 출력에서는 코드 블록에 복사 버튼이 붙는다. `strong: true`(선택)는 사용자가 강조하라고 한 이름만 쓰며 표 밖에서 볼드로 나온다.
- `document.hideSources: true`(선택): 사용자가 출처 절을 빼라고 했을 때만 쓴다. `sources` 는 근거 참조용으로 그대로 둔다.
- `metrics`: `raw`(원문 표기), `value`(소수 문자열), `unit`, `period`, `subject`(대상 id), `sourceRef`, `locator`, `certainty`(observed|estimated|conditional|unverified). 강조할 핵심 값에 `key: true` 를 하나 이상 둔다.
- `calculations`: `op`(add, sub, mul, div, sum, mean, ratio, pctChange), `inputs`, `axis`(period|group), `unit`, `round {places, mode}`, `display`(signed|abs). 값은 스크립트가 정확히 계산하므로 결과를 직접 쓰지 않는다.
- `findings`: `kind`(status|cause), `claim`(한 문장), `conditions`, `certainty`, `evidenceRefs`, `actionRefs`(조치가 있을 때만, 없으면 빈 배열). 주장에 딸린 항목 나열은 `items`(선택, 명사구 허용)에 하나씩 넣으면 주장 아래 하위 목록으로 나온다. 항목이 `라벨: 내용` 꼴이면 라벨이 굵게 나오고, `1. `, `2. ` 로 시작하면 번호 목록이 된다. `conditions` 는 산정·적용 조건에만 쓴다. `actionAfterItems: true`(선택)면 조치 바로가기가 마지막 항목 아래에 붙는다.
- `actions`: `kind` direct|investigate|conditional, `do`, `items`(선택, 조치 칸 안의 하위 목록), `effect {kind, sentence}`(kind: money|time|errorRate|throughput|qualitative), `conditions`(선택), `status`, `findingRefs`, `entityRefs`. investigate 는 `target`·`obtains`·`decides`, conditional 은 `when`·`then` 이 더 필요하다.
- `sections[].subsections[]`: 순서만 적는다. 내용은 `paragraphs`(문단 배열, 문단 하나는 한 문장씩 담은 문자열 배열이고 문장마다 줄바꿈된다), `findingRefs`(불릿으로 나오는 현황·원인), 표·도식·이미지를 필요한 것만 골라 쓴다. 문단도 문장 검사(합니다체 금지 등)를 받는다. 번호와 앵커는 렌더러가 만든다. 표·차트·도식·이미지는 `tableRefs`·`chartRefs`·`diagramRefs`·`imageRefs` 로 붙인다. 도식은 표 뒤에 나오고, `diagramsFirst: true`(선택)면 하위 절 제목 바로 아래에 나온다.
- `summaryRefs`(finding·지표 참조, 맨 앞 요약으로 나오는 결론. 사용자가 요약을 빼라고 했을 때만 비우고 `STRUCT-003` 을 `directives` 에 적는다), `recommendationRefs`(우선순위 순 조치, 비우면 권장 조치안 절이 나오지 않는다). 메타(`document.meta`)·조치·지표는 생략할 수 있다. 지표와 계산이 모두 비어 있으면 `key` 가 필요 없다. 하나라도 있으면 핵심 값에 `key: true` 를 둔다.
- `tables`: 열 `kind` 는 `metric`(수치나 `{m:id}` 하나), `label`(짧은 라벨), `text`(문장 허용, 질문지·설명 열). 수치는 `{m:id}` 또는 `{c:id}` 로 참조하고 라벨 속 숫자가 이름의 일부이면 `{e:id}` 를 쓴다. `charts`: 가로 막대만, 항목마다 `metricRef` 와 색 id(neutral, increase, decrease, category-N).
- `tables`·`diagrams` 의 `hideTitle: true`(선택): 하위 절 제목과 겹치는 표·도식 제목을 화면에서 뺀다. `title` 은 그림의 대체 글로 계속 쓰이므로 필수다.
- `diagrams`(선택): 흐름도(`kind: "flow"`) 또는 Mermaid(`kind: "mermaid"`). `{id, title, kind: "flow", nodes: [{id, entityRef, color?}], edges: [{from, to}]}`. 노드 이름은 `entityRef` 가 가리키는 대상 이름이라 자유 문자열을 받지 않는다. 노드 id 는 그 흐름도 안에서만 쓴다. 색은 neutral 이나 category-N. 배치는 렌더러가 정한다(넓은 화면은 왼쪽→오른쪽, 좁은 화면은 위→아래). 간선 없는 노드, 순환, 다른 노드를 가로지르는 간선은 lint 가 거부하고 노드는 프로필 상한(기본 12개)까지만 둔다. Markdown 에서는 같은 데이터로 `mermaid flowchart LR` 블록이 나온다.
- Mermaid 도식: `{id, title, kind: "mermaid", source}`. `source` 는 Mermaid 원문 그대로다(시퀀스, 상태, 간트 등 모든 종류). export 때 Chromium 으로 밝은·어두운 SVG 를 미리 그려 HTML 에 `<img>` 로 넣고, Markdown 에는 ` ```mermaid ` 블록으로 넣는다. 문법 오류는 export 가 `source` 필드로 알려 준다. 도식 안 글자는 문장 검사를 받지 않으므로 수치는 본문 문장에 `{m:id}` 로 쓴다.
- `images`(선택): `{id, title, file, alt, sourceRef?}`. `file` 은 report.json 기준 상대 경로(png, jpg, gif, webp, svg, 5MB 이하)다. HTML 에는 data URI 로 들어가 파일 하나로 전달되고, Markdown 은 out/ 기준 상대 링크라 이미지 파일을 함께 보내야 한다. `alt` 에 그림이 보여 주는 내용을 쓴다.
- `directives`: 사용자가 특정 문장을 그대로 두라고 했을 때만 `{id, instruction, kind: "preserve", rules, refs}` 로 적는다. 도구가 스스로 만들지 않는다.

## 예시 (가상 값)

```json
{
  "document": {
    "name": "가상 결재 대기 현황",
    "meta": [{ "label": "기간", "value": "2026-10 ~ 2026-11" }],
    "lang": "ko",
    "profile": "default",
    "output": { "formats": ["html"], "target": "file", "theme": "light" }
  },
  "sources": [{ "id": "src-queue", "title": "결재 대기 기록", "file": "data/queue.csv", "locator": "rows 2-41" }],
  "entities": [{ "id": "ent-flow", "text": "구매 결재", "kind": "name" }],
  "metrics": [
    { "id": "m-wait-oct", "raw": "40건", "value": "40", "unit": "건", "period": "2026-10", "subject": "ent-flow", "sourceRef": "src-queue", "locator": "row 2", "certainty": "observed" },
    { "id": "m-wait-nov", "raw": "50건", "value": "50", "unit": "건", "period": "2026-11", "subject": "ent-flow", "sourceRef": "src-queue", "locator": "row 22", "certainty": "observed", "key": true }
  ],
  "calculations": [
    { "id": "c-wait-up", "op": "pctChange", "inputs": ["m-wait-oct", "m-wait-nov"], "axis": "period", "unit": "%", "round": { "places": 0, "mode": "half-up" }, "display": "abs" }
  ],
  "findings": [
    {
      "id": "f-wait-up",
      "kind": "status",
      "claim": "{e:ent-flow} 대기 건수 {m:m-wait-oct}에서 {m:m-wait-nov}로 {c:c-wait-up} 증가",
      "conditions": ["반려 후 재상신 건 제외"],
      "certainty": "observed",
      "evidenceRefs": ["m-wait-oct", "m-wait-nov", "c-wait-up"],
      "actionRefs": ["a-delegate"]
    }
  ],
  "actions": [
    {
      "id": "a-delegate",
      "title": "부재 시 대결자 자동 지정",
      "kind": "direct",
      "do": "{e:ent-flow} 결재자 부재 시 대결자 자동 지정",
      "effect": { "kind": "time", "sentence": "부재 기간 대기 해소" },
      "conditions": ["대결자는 같은 부서 상위 직급"],
      "status": "미적용",
      "findingRefs": ["f-wait-up"],
      "entityRefs": ["ent-flow"]
    }
  ],
  "sections": [
    { "id": "sec-wait", "title": "대기 건수", "subsections": [{ "id": "sub-trend", "title": "월별 추이", "findingRefs": ["f-wait-up"], "actionRef": "a-delegate" }] }
  ],
  "summaryRefs": [{ "ref": "f-wait-up" }],
  "recommendationRefs": ["a-delegate"],
  "tables": [],
  "charts": [],
  "quotes": [],
  "directives": []
}
```
