# report.json 쓰는 법

스키마는 `schemas/report.schema.json` 이고 모든 단계에서 모르는 필드는 오류다. HTML, CSS, 클래스 이름은 어느 필드에도 넣지 않는다.

## 문장

- 문장 하나가 문자열 하나다. 여러 문장은 배열 원소로 나눈다(`conditions` 등).
- 숫자와 등록한 대상 이름은 문장에 직접 쓰지 않고 참조한다: `{m:id}` 지표, `{c:id}` 계산, `{e:id}` 대상, `{l:id}` 출처 링크, `{q:id}` 인용. 중괄호 글자는 `{{`·`}}`.
- 명사형으로 끝낸다(합니다체·해요체 금지). 작성자가 한 일이 아니라 분석 대상의 상태를 쓴다.

## 객체

- `metrics`: `raw`(원문 표기), `value`(소수 문자열), `unit`, `period`, `subject`(대상 id), `sourceRef`, `locator`, `certainty`(observed|estimated|conditional|unverified). 강조할 핵심 값에 `key: true` 를 하나 이상 둔다.
- `calculations`: `op`(add, sub, mul, div, sum, mean, ratio, pctChange), `inputs`, `axis`(period|group), `unit`, `round {places, mode}`, `display`(signed|abs). 값은 스크립트가 정확히 계산하므로 결과를 직접 쓰지 않는다.
- `findings`: `kind`(status|cause), `claim`(한 문장), `conditions`, `certainty`, `evidenceRefs`, `actionRefs`(하나 이상). 주장에 딸린 항목 나열은 `items`(선택, 명사구 허용)에 하나씩 넣으면 주장 아래 하위 목록으로 나온다. `conditions` 는 산정·적용 조건에만 쓴다.
- `actions`: `kind` direct|investigate|conditional, `do`, `effect {kind, sentence}`(kind: money|time|errorRate|throughput|qualitative), `conditions`(선택), `status`, `findingRefs`, `entityRefs`. investigate 는 `target`·`obtains`·`decides`, conditional 은 `when`·`then` 이 더 필요하다.
- `sections[].subsections[]`: 순서만 적는다. 번호와 앵커는 렌더러가 만든다. 표·차트·흐름도는 `tableRefs`·`chartRefs`·`diagramRefs` 로 붙인다.
- `summaryRefs`(finding·지표 참조), `recommendationRefs`(우선순위 순 조치).
- `tables`: 셀에는 숫자 대신 `{m:id}` 나 짧은 라벨만. `charts`: 가로 막대만, 항목마다 `metricRef` 와 색 id(neutral, increase, decrease, category-N).
- `diagrams`(선택): 흐름도만. `{id, title, kind: "flow", nodes: [{id, entityRef, color?}], edges: [{from, to}]}`. 노드 이름은 `entityRef` 가 가리키는 대상 이름이라 자유 문자열을 받지 않는다. 노드 id 는 그 흐름도 안에서만 쓴다. 색은 neutral 이나 category-N. 배치는 렌더러가 정한다(넓은 화면은 왼쪽→오른쪽, 좁은 화면은 위→아래). 간선 없는 노드, 순환, 다른 노드를 가로지르는 간선은 lint 가 거부하고 노드는 프로필 상한(기본 12개)까지만 둔다. Markdown 에서는 같은 데이터로 `mermaid flowchart LR` 블록이 나온다.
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
