# couch-report rules 0.1.0

Generated from rules/rules.json and ../couch-prose/rules.json by scripts/rules-doc.mjs. Do not edit by hand.
Report examples set JSON pointers on the example report in scripts/lib/rules.mjs; null deletes, "-" appends.

## Principles

- reader-focus: 독자 중심 서술. 작성자의 처리 과정 대신 분석 대상의 상태와 독자의 판단에 필요한 내용을 제시함.
- action-link: 현황과 조치의 연결. 관측 결과를 바꿀 수 있는 대상과 행동을 연결함.
- explicit-condition: 판단 조건의 명시. 확인, 검토, 판단의 반복 대신 어떤 조건에서 무엇을 할지 제시함.
- role-separation: 정보 역할의 분리. 제목, 메타정보, 요약, 조치, 수치 비교, 근거가 서로 다른 역할을 맡게 함.
- reading-unit: 읽기 단위와 계층의 일치. 사실, 문장, 목록, 절의 경계를 시각적으로 드러냄.
- no-idle-repetition: 역할 없는 반복 제거. 목록의 개수, 이미 제시한 결론, 차트에서 바로 읽히는 정보를 반복 설명하지 않음.
- meaning-preservation: 의미 보존. 문체 교정 중 수치, 대상, 부정, 조건, 시제, 가능성, 관측 범위를 바꾸지 않음.
- meaningful-emphasis: 의미에 대응하는 강조. 장식보다 핵심 수치와 비교 관계에 시각적 강조를 배정함.

## CHART-001

- principle: 독자 중심 서술 (reader-focus)
- purpose: 각 표시 항목에 이름, 값, 단위를 직접 표시함.
- applies to: report, chart, html
- stage: static, severity: error, fixable: no
- scope: 보고서 입력에서는 막대마다 대상 이름과 단위를 만들 수 있는지 판정함. HTML에서는 SVG 막대마다 같은 묶음 안에 이름 텍스트와 수치 텍스트가 있는지, 흐름도(data-kind="flow") 노드마다 이름 텍스트가 하나 있는지 판정함.
- exclusions: none
- fail: `{"set":{"/metrics/0/unit":"","/charts/-":{"id":"ch1","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"neutral"},{"id":"b2","metricRef":"m2","color":"decrease"}]}}}` (report)
- pass: `{"set":{"/charts/-":{"id":"ch1","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"neutral"},{"id":"b2","metricRef":"m2","color":"decrease"}]}}}` (report)

## CHART-002

- principle: 독자 중심 서술 (reader-focus)
- purpose: 범례, 호버, 툴팁, title 속성만으로 필수 정보를 제공하지 않음.
- applies to: report, chart, html
- stage: static, severity: error, fixable: no
- scope: 보고서 입력에서는 차트 제목에 수치나 수치 참조가 있는지 판정함. HTML에서는 SVG의 title 요소나 title 속성에만 있고 텍스트 라벨에는 없는 수치를 찾음.
- exclusions: none
- fail: `{"set":{"/charts/-":{"id":"ch1","title":"처리 시간 240ms에서 180ms","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"neutral"},{"id":"b2","metricRef":"m2","color":"decrease"}]}}}` (report)
- pass: `{"set":{"/charts/-":{"id":"ch1","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"neutral"},{"id":"b2","metricRef":"m2","color":"decrease"}]}}}` (report)

## CHART-003

- principle: 의미 보존 (meaning-preservation)
- purpose: 라벨과 도형을 같은 데이터 참조에서 생성함.
- applies to: report, chart
- stage: static, severity: error, fixable: no
- scope: 막대마다 수치 참조 하나를 두고 렌더러가 그 참조에서 막대 길이와 라벨을 함께 만드는지 판정함. 수치가 아닌 참조와 한 차트 안의 중복 참조를 거부함.
- exclusions: none
- fail: `{"set":{"/charts/-":{"id":"ch1","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"e1","color":"neutral"}]}}}` (report)
- pass: `{"set":{"/charts/-":{"id":"ch1","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"neutral"},{"id":"b2","metricRef":"m2","color":"decrease"}]}}}` (report)

## CHART-004

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 색은 자유 문자열 대신 의미 ID와 승인된 색상표로 관리함.
- applies to: html
- stage: static, severity: error, fixable: no
- scope: 보고서 입력의 색은 스키마가 의미 ID로 제한함. HTML에서는 SVG 도형의 채움과 선 색이 승인된 색상표에 있는지 판정함.
- exclusions: none
- fail: `"<svg role=\"img\"><g><text>정산 배치</text><rect width=\"80\" height=\"16\" fill=\"#ff00ff\"></rect><text>240ms</text></g></svg>"` (html)
- pass: `"<svg role=\"img\"><title>기간별 처리 시간</title><g><text>정산 배치</text><rect width=\"80\" height=\"16\" fill=\"#8c8c8c\"></rect><text>240ms</text></g></svg>"` (html)

## CHART-005

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 범주를 색으로 구분하는 차트는 색 하나에 항목 하나를 대응시킴.
- applies to: report, chart
- stage: static, severity: error, fixable: no
- scope: 한 차트 안에서 같은 범주 색을 두 항목에 쓰는지 판정함.
- exclusions: none
- fail: `{"set":{"/entities/-":{"id":"e2","text":"대사 배치","kind":"name"},"/metrics/-":{"id":"m3","raw":"200ms","value":"200","unit":"ms","period":"2026-11","subject":"e2","sourceRef":"s1","certainty":"observed"},"/charts/-":{"id":"ch1","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"category-1"},{"id":"b3","metricRef":"m3","color":"category-1"}]}}}` (report)
- pass: `{"set":{"/entities/-":{"id":"e2","text":"대사 배치","kind":"name"},"/metrics/-":{"id":"m3","raw":"200ms","value":"200","unit":"ms","period":"2026-11","subject":"e2","sourceRef":"s1","certainty":"observed"},"/charts/-":{"id":"ch1","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"category-1"},{"id":"b3","metricRef":"m3","color":"category-2"}]}}}` (report)

## CHART-006

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 문서 전체에서 같은 의미는 같은 색 체계를 사용함.
- applies to: report, chart
- stage: static, severity: error, fixable: no
- scope: 같은 수치가 차트마다 다른 색을 쓰는지, 같은 범주 색이 차트마다 다른 대상을 나타내는지 판정함.
- exclusions: none
- fail: `{"set":{"/charts/0":{"id":"ch1","title":"이전 기간 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"neutral"}]},"/charts/1":{"id":"ch2","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b2","metricRef":"m1","color":"category-1"}]}}}` (report)
- pass: `{"set":{"/charts/0":{"id":"ch1","title":"이전 기간 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"neutral"}]},"/charts/1":{"id":"ch2","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b2","metricRef":"m1","color":"neutral"}]}}}` (report)

## CHART-007

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 증가, 감소 같은 의미 색을 다른 범주를 나타내는 색으로 재사용하지 않음.
- applies to: report, chart
- stage: static, severity: error, fixable: no
- scope: increase와 decrease 색은 같은 대상의 직전 막대 대비 실제 증감 방향과 일치할 때만 허용함. 첫 막대나 대상이 다른 범주 차트의 증감 색은 거부함. 직전 값이 0이면 증감 방향을 판정하지 않음(기준값 0은 DATA-003이 판정함).
- exclusions: none
- fail: `{"set":{"/charts/-":{"id":"ch1","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"neutral"},{"id":"b2","metricRef":"m2","color":"increase"}]}}}` (report)
- pass: `{"set":{"/charts/-":{"id":"ch1","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"neutral"},{"id":"b2","metricRef":"m2","color":"decrease"}]}}}` (report)

## CHART-008

- principle: 읽기 단위와 계층의 일치 (reading-unit)
- purpose: 직접 라벨을 배치할 수 없거나 구별 가능한 팔레트가 부족하면 차트나 흐름도를 분리하거나 수치표로 표현함.
- applies to: report, chart, diagram
- stage: static, severity: error, fixable: no
- scope: 범주 색 수가 색상표의 범주 색보다 많은지와, 320px 화면에서 추정한 라벨 너비(한글 1em, 그 밖의 문자 0.6em)가 라벨 칸을 넘는지 판정함. 흐름도는 노드 수가 프로필 상한을 넘는지, 넓은 배치와 좁은 배치에서 노드 라벨이 정해진 너비에 들어가는지, 간선이 다른 노드를 지나는지 판정함.
- exclusions: none
- fail: `{"set":{"/charts/-":{"id":"ch1","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"category-5"}]}}}` (report)
- pass: `{"set":{"/charts/-":{"id":"ch1","title":"기간별 처리 시간","kind":"bar","items":[{"id":"b1","metricRef":"m1","color":"neutral"},{"id":"b2","metricRef":"m2","color":"decrease"}]}}}` (report)

## CHART-009

- principle: 정보 역할의 분리 (role-separation)
- purpose: 무채색 본문, 구분선, 배경은 범주를 나타내는 색 매핑과 구별함.
- applies to: html
- stage: static, severity: error, fixable: no
- scope: SVG 도형의 색이 테마의 본문, 보조 글자, 구분선, 배경 색과 같은지 판정함. 라벨 텍스트는 currentColor로 본문 색을 따름.
- exclusions: none
- fail: `"<svg role=\"img\"><g><text>정산 배치</text><rect width=\"80\" height=\"16\" fill=\"#d9d9d9\"></rect><text>240ms</text></g></svg>"` (html)
- pass: `"<svg role=\"img\"><title>기간별 처리 시간</title><g><text>정산 배치</text><rect width=\"80\" height=\"16\" fill=\"#8c8c8c\"></rect><text>240ms</text></g></svg>"` (html)

## CHART-010

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 임의 SVG 대신 렌더러가 생성한 도형과 텍스트만 허용함.
- applies to: html
- stage: static, severity: error, fixable: no
- scope: SVG가 role=img이고 허용 요소(svg, title, g, rect, line, polygon, text, tspan)만 담는지 판정함. polygon은 흐름도 화살촉에 씀. 차트 의미는 다른 CHART 규칙에서 판정함.
- exclusions: none
- fail: `"<svg><circle r=\"4\"></circle></svg>"` (html)
- pass: `"<svg role=\"img\"><g><rect width=\"10\" height=\"4\"></rect><text>처리 시간</text></g></svg>"` (html)

## DATA-001

- principle: 의미 보존 (meaning-preservation)
- purpose: freeze 기준 목록의 보호 수치, 고유명사, finding이 변경, 소실, 대상 변경 없이 남게 함.
- applies to: report, metric, entity, finding
- stage: static, severity: error, fixable: no
- scope: 기준 목록과 현재 report.json의 원문, 값, 부호, 단위, 기간, 대상, 이름 표기를 비교함. 원자료 자체의 진실성은 판정하지 않음.
- exclusions: 같은 원문, 값, 단위, 기간, 대상의 수치나 같은 원문 이름이 다른 ID로 남으면 구조 이동과 중복 제거로 허용함.
- fail: `{"set":{"/metrics/0/value":"250","/metrics/0/raw":"250ms"},"before":{}}` (report)
- pass: `{"set":{},"before":{}}` (report)

## DATA-002

- principle: 의미 보존 (meaning-preservation)
- purpose: 문장의 수치와 고유명사를 자유 문자열 대신 출처나 계산식이 등록된 참조로 표시함.
- applies to: report, claim, condition, item, action, effect, status, summary, metric, calculation
- stage: static, severity: error, fixable: no
- scope: 문장 텍스트 노드의 숫자, 등록된 고유명사 원문의 문자열 포함, sourceRef와 from이 모두 없는 수치, 등록되지 않은 계산 입력을 판정함. 숫자 없이 쓴 수량 표현은 판정하지 않음.
- exclusions: 표 셀의 숫자는 DATA-004에서 판정함. 참조 토큰 안의 값과 이름은 검사하지 않음. 한 주장의 items 전체가 1부터 차례로 붙은 'N. ' 번호로 시작하면 그 번호는 순서 표시로 보고 판정하지 않음.
- fail: `{"set":{"/actions/0/status":"대상 3건 미적용"}}` (report)
- pass: `{"set":{}}` (report)

## DATA-003

- principle: 의미 보존 (meaning-preservation)
- purpose: 계산의 단위, 기간, 대상 호환성과 집계 관계, 분모, 가중치, 반올림 결과를 검사함.
- applies to: report, calculation, metric
- stage: static, severity: error, fixable: no
- scope: 정확한 십진 분수로 계산하고 연산별 호환성, partOf와 중복 ID에 의한 중복 합산, 가산성, 0 분모, 가중치 개수, from 수치와 반올림 결과의 일치를 판정함. 지표 정의의 의미 적합성은 판정하지 않음.
- exclusions: axis period 비교는 기간 차이를, axis group 비교는 대상 차이를 허용함. ratio는 단위가 다른 입력을 허용함.
- fail: `{"set":{"/metrics/1/unit":"s","/metrics/1/raw":"180s"}}` (report)
- pass: `{"set":{}}` (report)

## DATA-004

- principle: 의미 보존 (meaning-preservation)
- purpose: 요약, 표, 차트, 조치 효과에 표시한 같은 수치가 하나의 참조에서 나오게 함.
- applies to: report, table, metric
- stage: static, severity: error, fixable: no
- scope: 참조 대신 숫자를 적은 표 셀과 대상, 기간, 단위가 같지만 값이 다른 수치를 판정함. 차트 항목은 스키마상 참조만 받음.
- exclusions: 요약과 조치 효과 문장의 숫자는 DATA-002에서 판정함.
- fail: `{"set":{"/tables/0/rows/0/cells/1":"240"}}` (report)
- pass: `{"set":{}}` (report)

## DATA-005

- principle: 의미 보존 (meaning-preservation)
- purpose: 추정값을 확정값으로 바꾸거나 산정 조건을 지운 수정을 거부함.
- applies to: report, finding, metric
- stage: static, severity: error, fixable: no
- scope: unverified, conditional, estimated, observed 순서로 확실성이 높아진 수정과 기준 목록의 finding 조건 삭제를 판정함. 조건 문구의 의미 변경은 판정하지 않음.
- exclusions: 확실성을 낮추는 수정과 조건 추가는 허용함.
- fail: `{"set":{},"before":{"/findings/0/certainty":"estimated"}}` (report)
- pass: `{"set":{},"before":{}}` (report)

## DATA-006

- principle: 의미 보존 (meaning-preservation)
- purpose: 출처 ID와 원문 위치, 스냅샷 해시를 네트워크 없이 해석할 수 있게 함.
- applies to: report, source, metric, entity, quote
- stage: static, severity: error, fixable: no
- scope: 알 수 없는 sourceRef, 없는 스냅샷 파일, sha256 불일치, 형식이 잘못된 URL, 파일 범위를 넘는 행 위치를 판정함. 링크가 존재한다는 사실을 주장의 입증으로 기록하지 않음.
- exclusions: 로컬 파일이 없는 출처의 행 위치는 범위를 판정하지 않음.
- fail: `{"set":{"/sources/0/url":"https://exa mple"}}` (report)
- pass: `{"set":{}}` (report)

## DESIGN-001

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 한글을 지원하는 산세리프 한 벌을 본문, 제목, 수치에 씀.
- applies to: html
- stage: static, severity: error, fixable: no
- scope: CSS font-family와 font 선언의 세리프 서체를 판정함. 실제 로딩된 서체는 렌더 검사에서 판정함.
- exclusions: sans-serif 일반명은 허용함.
- fail: `"<style>body{font-family:Georgia,serif}</style><p>기간</p>"` (html)
- pass: `"<style>body{font-family:\"Noto Sans KR\",sans-serif}</style><p>기간</p>"` (html)

## DESIGN-002

- principle: 읽기 단위와 계층의 일치 (reading-unit)
- purpose: 본문 최대 너비 820px의 단일 컬럼으로 배치함.
- applies to: html
- stage: static, severity: error, fixable: no
- scope: 820px을 넘는 max-width, 다단, float, 정의 목록과 표 밖의 grid 열을 판정함. 실제 너비는 렌더 검사에서 판정함.
- exclusions: 정의 목록과 표의 열은 허용함.
- fail: `"<style>body{max-width:1200px}</style><p>기간</p>"` (html)
- pass: `"<style>body{max-width:820px}</style><p>기간</p>"` (html)

## DESIGN-003

- principle: 읽기 단위와 계층의 일치 (reading-unit)
- purpose: 좁은 화면에서 고정 여백을 뺀 가용 너비에 맞춤.
- applies to: html
- stage: static, severity: error, fixable: no
- scope: 320px을 넘는 고정 width와 min-width를 판정함. 실제 넘침은 렌더 검사에서 판정함.
- exclusions: 표, 이미지, 코드 블록은 자체 스크롤로 허용함.
- fail: `"<style>main{width:960px}</style><main>기간</main>"` (html)
- pass: `"<style>main{width:100%}</style><main>기간</main>"` (html)

## DESIGN-004

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 흰 바탕과 무채색 본문을 씀.
- applies to: html
- stage: static, severity: error, fixable: no
- scope: 크림색 계열 배경과 본문 요소의 유채색 글자색을 판정함. 대비는 렌더 검사에서 판정함.
- exclusions: 차트의 의미 색은 CHART 규칙에서 다룸.
- fail: `"<style>body{background:#fdf6e3}</style><p>기간</p>"` (html)
- pass: `"<style>body{background:#ffffff;color:#1a1a1a}</style><p>기간</p>"` (html)

## DESIGN-005

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 본문 강조를 지정된 핵심 수치와 붙은 단위에만 씀.
- applies to: report, metric, calculation, markdown, html
- stage: static, severity: error, fixable: no
- scope: 보고서 입력에서는 key로 지정한 수치의 원문이 수치와 단위만 담는지와 key 수치가 하나 이상 있는지 판정함. 문서에서는 본문의 strong, b, 굵게 표시가 수치와 단위만 담는지 판정함.
- exclusions: 제목, 표 헤더, 정의 목록 라벨과 조치 라벨의 굵기는 허용함.
- fail: `"- 처리 시간 **크게 줄어든 상태**\n"` (markdown)
- pass: `"- 처리 시간 **240ms** 감소\n"` (markdown)

## DESIGN-006

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 제목, 표 헤더, 정의 목록 라벨에만 역할에 필요한 굵기를 씀.
- applies to: html
- stage: static, severity: error, fixable: no
- scope: 제목, th, dt, strong, b 밖의 굵은 font-weight 선언을 판정함.
- exclusions: none
- fail: `"<style>p{font-weight:700}</style><p>기간</p>"` (html)
- pass: `"<style>th,dt{font-weight:700}</style><p>기간</p>"` (html)

## DESIGN-007

- principle: 읽기 단위와 계층의 일치 (reading-unit)
- purpose: 수치 비교표와 조치 정의 목록에 행과 열의 경계를 표시함.
- applies to: html
- stage: static, severity: error, fixable: no
- scope: 표와 정의 목록이 있을 때 th, td 또는 dt, dd에 테두리 선언이 있는지 판정함. 실제 선 표시는 렌더 검사에서 판정함.
- exclusions: none
- fail: `"<table><tr><th>기간</th></tr><tr><td>이전</td></tr></table>"` (html)
- pass: `"<style>th,td{border:1px solid #d9d9d9}</style><table><tr><th>기간</th></tr><tr><td>이전</td></tr></table>"` (html)

## DESIGN-008

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 제목 위 라벨, 왼쪽 강조 띠, KPI 숫자 타일, 배경 박스, 장식 의사 요소를 쓰지 않음.
- applies to: markdown, html
- stage: static, severity: error, fixable: no
- scope: 클래스명과 무관하게 CSS 선언과 요소 구조로 판정함. 선택자 매칭은 마지막 단순 선택자 기준이며 동적 DOM은 범위 밖임.
- exclusions: 프로필 구분선 색의 dt, dd, th, td 격자선은 강조 띠로 보지 않음. html, body, 표의 배경과 테마 바탕색과 같은 배경은 허용함. 인라인 code의 배경은 프로필 테마의 code 배경색과 같을 때만 허용함.
- fail: `"<style>li{border-left:4px solid #22aa66}</style><ul><li>기간</li></ul>"` (html)
- pass: `"<style>dt,dd{border:1px solid #d9d9d9}</style><dl><dt>조치</dt><dd>캐시 적용</dd></dl>"` (html)

## DESIGN-009

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 그라데이션, 그림자, 발광, 배경 장식, 애니메이션을 쓰지 않음.
- applies to: html
- stage: static, severity: error, fixable: no
- scope: CSS 변수와 의사 요소를 포함한 선언 값의 gradient, shadow, glow filter, animation, transition, keyframes를 판정함.
- exclusions: none
- fail: `"<style>.x{box-shadow:0 1px 4px #333333}</style><p class=\"x\">기간</p>"` (html)
- pass: `"<style>.x{border:1px solid #d9d9d9}</style><p class=\"x\">기간</p>"` (html)

## DESIGN-010

- principle: 의미에 대응하는 강조 (meaningful-emphasis)
- purpose: 자유 CSS 주입, 외부 스타일, 스크립트와 이벤트 속성을 허용하지 않음.
- applies to: markdown, html
- stage: static, severity: error, fixable: no
- scope: script, 이벤트 속성, javascript URL, 외부 스타일시트와 @import, iframe, object, embed를 범위 밖 항목으로 보고함. 동적으로 만들어지는 DOM은 검사 범위 밖임.
- exclusions: 스크립트는 실행하지 않고 위치만 보고함. target 이 artifact 인 출력에 렌더러가 넣는 댓글 스크립트는 패키지의 원본과 글자까지 같을 때만 허용함.
- fail: `"<p onclick=\"go()\">기간</p>"` (html)
- pass: `"<p>기간</p>"` (html)

## PROSE-001

- principle: 읽기 단위와 계층의 일치 (reading-unit)
- purpose: 일반 서술을 합니다체, 해요체 대신 개조식과 명사 종결로 씀.
- applies to: report, claim, condition, action, effect, status, summary, markdown, html
- stage: static, severity: error, fixable: no
- scope: 등록된 합니다체, 해요체 종결 목록이 문장 끝이나 문장 경계 앞에 오면 혼용 여부와 무관하게 오류로 판정함. 목록은 모든 종결을 망라하지 않으며 명사 종결의 문법적 완전성은 보증하지 않음.
- exclusions: 인용 토큰과 고유명사 토큰 안의 문구는 검사하지 않음.
- fail: `"{e:e1} 평균 처리 시간이 줄었습니다"` (sentence)
- pass: `"{e:e1} 평균 처리 시간 감소"` (sentence)

## PROSE-002

- principle: 독자 중심 서술 (reader-focus)
- purpose: 작성자의 계산, 반영, 제외, 수행 여부 대신 분석 대상의 상태를 서술함.
- applies to: report, claim, summary, effect, status, markdown, html
- stage: static, severity: error, fixable: no
- scope: finding 주장, 요약, 효과, 현황 문장에서 등록된 작성 작업 동사와 완료 표현의 결합을 판정함. 작업 보고인지 대상 상태인지의 의미 판단은 등록 패턴 밖에서 하지 않음.
- exclusions: 조건 필드의 제외 범위, 표본 기간, 추정 조건은 검사하지 않음.
- fail: `"재시도 실행 시간을 제외함"` (sentence)
- pass: `"재시도 실행 제외"` (sentence)

## PROSE-003

- principle: 독자 중심 서술 (reader-focus)
- purpose: 독자가 하지 않은 오해를 가정한 부정 대조와 반복 면책 표현을 쓰지 않음.
- applies to: report, claim, condition, action, effect, status, summary, markdown, html
- stage: static, severity: error, fixable: no
- scope: 등록된 부정 대조, 방어형 부정 종결, 면책 표현을 판정함. 대비가 독자에게 필요한지의 의미 판단은 하지 않음.
- exclusions: 양쪽에 수치 참조가 있는 실제 대비 문장은 허용함. 조건부 조치의 조건과 실행 문장의 부정어는 허용함. 조건 필드의 부정 조건은 허용함.
- fail: `"{e:e1} 지연은 일시적 현상이 아니라 구조적 원인"` (sentence)
- pass: `"{m:m1}이 아니라 {m:m2} 기준 비교"` (sentence)

## PROSE-004

- principle: 판단 조건의 명시 (explicit-condition)
- purpose: 구체적 대상과 결정 조건 없이 확인, 검토, 판단만 잇는 표현을 쓰지 않음.
- applies to: report, claim, action, effect, status, summary, markdown, html
- stage: static, severity: error, fixable: no
- scope: 검토, 확인, 판단 동사의 연쇄와 검토 필요류 종결을 판정함. 조치가 실제로 충분히 구체적인지는 판정하지 않음.
- exclusions: 대상과 얻을 정보를 적은 조사 행동은 등록 패턴에 걸리지 않으면 허용함. 미확인 같은 상태 표현은 금지하지 않음.
- fail: `"{e:e1} 처리 방식 검토 후 판단"` (sentence)
- pass: `"{e:e1} 단계별 처리 기록 확인"` (sentence)

## PROSE-005

- principle: 독자 중심 서술 (reader-focus)
- purpose: 근거를 제시하는 대신 확실성이나 신뢰도를 스스로 칭찬하지 않음.
- applies to: report, claim, condition, action, effect, status, summary, markdown, html
- stage: static, severity: error, fixable: no
- scope: 등록된 자기 평가 표현을 판정함. 근거의 실제 신뢰도는 판정하지 않음.
- exclusions: none
- fail: `"면밀하게 분석한 결과 {e:e1} 처리 시간 감소"` (sentence)
- pass: `"{e:e1} 평균 처리 시간 감소"` (sentence)

## PROSE-006

- principle: 독자 중심 서술 (reader-focus)
- purpose: 작성 규칙, 내부 작업 지시, 모델의 준수 여부를 본문에 드러내지 않음.
- applies to: report, claim, condition, action, effect, status, summary, markdown, html
- stage: static, severity: error, fixable: no
- scope: 등록된 지시 노출 표현을 판정함. 등록되지 않은 우회 표현은 판정 범위 밖임.
- exclusions: none
- fail: `"요청에 따라 개조식으로 정리한 처리 현황"` (sentence)
- pass: `"{e:e1} 평균 처리 시간 감소"` (sentence)

## PROSE-007

- principle: 역할 없는 반복 제거 (no-idle-repetition)
- purpose: 바로 이어지는 목록의 개수나 이미 보이는 문서 구조를 설명하지 않음.
- applies to: report, claim, condition, action, effect, status, summary, markdown, html
- stage: static, severity: error, fixable: no
- scope: 목록 개수 해설과 아래, 다음 같은 구조 지시 표현을 판정함. 구조 해설의 필요성은 판정하지 않음.
- exclusions: none
- fail: `"권장 조치는 세 가지"` (sentence)
- pass: `"{e:e1} 평균 처리 시간 감소"` (sentence)

## PROSE-008

- principle: 역할 없는 반복 제거 (no-idle-repetition)
- purpose: 같은 역할의 같은 문장, 같은 수치 참조의 결론을 반복 배치하지 않음.
- applies to: report, claim, condition, action, effect, status, summary, markdown, html
- stage: static, severity: error, fixable: no
- scope: 동일 역할의 동일 표시 문자열, 동일 역할의 동일 수치 참조 묶음, 등록된 반복 예고 표현을 판정함. 자유 서술의 의미 중복은 판정하지 않음.
- exclusions: 요약과 상세처럼 역할이 다른 재사용은 허용함. 조건 필드와 표 셀은 반복 검사에서 제외함. 차트 대체 설명은 반복 검사에서 제외함.
- fail: `"앞서 설명한 바와 같이 미적용"` (sentence)
- pass: `{"set":{}}` (report)

## PROSE-009

- principle: 읽기 단위와 계층의 일치 (reading-unit)
- purpose: 일반 서술의 중간점을 쉼표나 접속 표현으로 정리함.
- applies to: report, claim, condition, action, effect, status, summary, markdown, html
- stage: static, severity: error, fixable: yes
- scope: 일반 서술 문장의 중간점을 판정함. fix는 참조나 짧은 명사 목록을 나누는 중간점만 쉼표로 바꾸고 나머지는 재작성 진단으로 남김.
- exclusions: 고유명사 토큰 안의 중간점은 검사하지 않음.
- fail: `"{e:e1} 조회·집계 결과 캐시 적용"` (sentence)
- pass: `"{e:e1} 조회, 집계 결과 캐시 적용"` (sentence)

## PROSE-010

- principle: 판단 조건의 명시 (explicit-condition)
- purpose: 산정 조건을 한 문장에 누적하지 않고 조건 필드의 독립 항목으로 둠.
- applies to: report, claim, action, effect, status, summary, markdown, html
- stage: static, severity: error, fixable: no
- scope: 조건 표지어가 한 문장에 두 번 이상 나오는 경우를 판정함. 조건 하나의 적절성은 판정하지 않음.
- exclusions: 조건 필드와 조건부 조치의 when은 검사하지 않음.
- fail: `"재시도 제외, 야간 실행 기준 {e:e1} 평균 처리 시간 {m:m1}"` (sentence)
- pass: `"재시도 제외, 야간 실행 기준"` (sentence)

## PROSE-011

- principle: 현황과 조치의 연결 (action-link)
- purpose: 현황과 원인 finding마다 그 finding을 대상으로 명시한 조치를 연결함.
- applies to: report, finding, action
- stage: static, severity: error, fixable: no
- scope: actionRefs가 비었거나, 참조한 조치의 findingRefs에 해당 finding이 없거나, 조치의 findingRefs 또는 entityRefs가 빈 경우를 판정함. 조치 내용이 현황을 실제로 바꿀 수 있는지는 판정하지 않음.
- exclusions: 메타정보와 출처 목록에는 대응 조치를 요구하지 않음. 존재하지 않는 조치 참조는 STRUCT-013에서만 보고함.
- fail: `{"set":{"/findings/0/actionRefs":[]}}` (report)
- pass: `{"set":{}}` (report)

## STRUCT-001

- principle: 정보 역할의 분리 (role-separation)
- purpose: H1을 하나만 두고 문서 이름으로 씀.
- applies to: markdown, html
- stage: static, severity: error, fixable: no
- scope: 감사 문서와 빌드 결과의 H1 개수를 판정함. 보고서 입력은 렌더러가 문서 이름으로 H1을 하나 만듦.
- exclusions: none
- fail: `"# 처리 성능\n\n# 처리 시간\n"` (markdown)
- pass: `"# 처리 성능 점검\n\n기간: 2026-10\n\n### 요약\n\n- 처리 시간 **25%** 감소\n\n### 권장 조치안\n\n1. 캐시 적용\\\n   예상 효과: 대기 시간 단축\\\n   상세: [1-1. 처리 시간](#t)\n\n## 1. 처리 성능\n\n<a id=\"t\"></a>\n### 1-1. 처리 시간\n\n- 처리 시간 **240ms** → 대응: [1-1. 처리 시간](#t)\n\n* **조치**: 캐시 적용\n* **예상 효과**: 대기 시간 단축\n* **현황**: 미적용\n"` (markdown)

## STRUCT-002

- principle: 정보 역할의 분리 (role-separation)
- purpose: 기간 등의 메타정보를 제목 바로 아래 한 줄로 둠.
- applies to: markdown, html
- stage: static, severity: error, fixable: no
- scope: H1 다음 블록이 메타 문단인지 판정함. 메타 내용의 정확성은 판정하지 않음.
- exclusions: none
- fail: `"# 처리 성능\n\n### 요약\n"` (markdown)
- pass: `"# 처리 성능\n\n기간: 2026-10\n"` (markdown)

## STRUCT-003

- principle: 정보 역할의 분리 (role-separation)
- purpose: 제목과 메타 다음을 요약 H3와 불릿, 권장 조치안 H3와 번호 목록, 본문 순서로 구성함.
- applies to: markdown, html
- stage: static, severity: error, fixable: no
- scope: 첫 H2 앞 블록의 종류와 순서를 판정함. 요약 문장의 품질은 문체 규칙에서 다룸.
- exclusions: none
- fail: `"# 처리 성능\n\n기간: 2026-10\n\n## 1. 처리 시간\n"` (markdown)
- pass: `"# 처리 성능 점검\n\n기간: 2026-10\n\n### 요약\n\n- 처리 시간 **25%** 감소\n\n### 권장 조치안\n\n1. 캐시 적용\\\n   예상 효과: 대기 시간 단축\\\n   상세: [1-1. 처리 시간](#t)\n\n## 1. 처리 성능\n\n<a id=\"t\"></a>\n### 1-1. 처리 시간\n\n- 처리 시간 **240ms** → 대응: [1-1. 처리 시간](#t)\n\n* **조치**: 캐시 적용\n* **예상 효과**: 대기 시간 단축\n* **현황**: 미적용\n"` (markdown)

## STRUCT-004

- principle: 읽기 단위와 계층의 일치 (reading-unit)
- purpose: 본문 H2는 N., 하위 H3는 N-M. 형식의 연속 번호로 씀.
- applies to: markdown, html
- stage: static, severity: error, fixable: no
- scope: 본문 H2와 H3 제목 앞 번호가 순서와 일치하는지 판정함.
- exclusions: 요약과 권장 조치안 H3는 본문 번호 대상이 아님.
- fail: `"## 처리 성능\n\n### 1-2. 처리 시간\n"` (markdown)
- pass: `"## 1. 처리 성능\n\n### 1-1. 처리 시간\n"` (markdown)

## STRUCT-005

- principle: 정보 역할의 분리 (role-separation)
- purpose: 본문 헤딩에 주제명을 쓰고 선언형 종결, 근거 없는 우열 표현, 수치를 쓴 기사형 제목을 쓰지 않음.
- applies to: report, heading, markdown, html
- stage: static, severity: error, fixable: yes
- scope: 절과 하위 절 제목의 선언형 종결, 등록된 우열 표현, 숫자, 기사형 문장 부호를 판정함. 주제명의 적절성은 판정하지 않음.
- exclusions: 번호는 렌더러가 생성하므로 fix가 위치와 맞는 번호 접두를 지움.
- fail: `"처리 시간이 크게 줄었음"` (sentence)
- pass: `"처리 시간"` (sentence)

## STRUCT-006

- principle: 읽기 단위와 계층의 일치 (reading-unit)
- purpose: 현황과 원인을 finding 불릿으로 씀.
- applies to: markdown, html
- stage: static, severity: error, fixable: no
- scope: 본문 절 안의 일반 문단을 판정함. 불릿 내용의 원자성은 판정하지 않음.
- exclusions: 메타 문단과 출처 절은 제외함.
- fail: `"## 1. 처리 성능\n\n처리 시간이 늘어난 상태\n"` (markdown)
- pass: `"## 1. 처리 성능\n\n- 처리 시간 증가\n"` (markdown)

## STRUCT-007

- principle: 현황과 조치의 연결 (action-link)
- purpose: 조치가 다른 하위 절에 있는 finding은 HTML의 조치 칩 또는 Markdown의 → 대응: N-M. 제목 링크로 그 하위 절을 가리키게 함. 조치가 같은 하위 절에 있으면 링크를 생략함.
- applies to: report, finding, subsection, markdown, html
- stage: static, severity: error, fixable: no
- scope: finding이 참조한 조치가 어떤 하위 절의 actionRef도 아니거나 둘 이상의 하위 절에 배치된 경우를 판정함. 링크 문구와 번호는 렌더러가 절 ID와 순서에서 생성함.
- exclusions: none
- fail: `{"set":{"/sections/0/subsections/0/actionRef":null}}` (report)
- pass: `{"set":{}}` (report)

## STRUCT-008

- principle: 현황과 조치의 연결 (action-link)
- purpose: 권장 조치안의 각 항목에 예상 효과와 상세 절 링크를 포함함.
- applies to: report, action, markdown, html
- stage: static, severity: error, fixable: no
- scope: recommendationRefs의 조치에 effect가 없거나 상세 하위 절이 없는 경우를 판정함. 효과의 크기나 타당성은 판정하지 않음.
- exclusions: none
- fail: `{"set":{"/actions/0/effect":null}}` (report)
- pass: `{"set":{}}` (report)

## STRUCT-009

- principle: 판단 조건의 명시 (explicit-condition)
- purpose: 조치 상세를 조치, 예상 절감 또는 예상 효과, 산정 조건, 현황의 정의 목록으로 구성할 필드를 갖춤.
- applies to: report, action, markdown, html
- stage: static, severity: error, fixable: no
- scope: do, effect, status 누락과 조사 조치의 target, obtains, decides 누락, 조건부 조치의 when, then 누락을 판정함. 필드 내용의 구체성은 문체 규칙에서 다룸.
- exclusions: 산정 조건은 근거가 있을 때만 기재하므로 빈 목록을 허용함.
- fail: `{"set":{"/actions/0/kind":"investigate"}}` (report)
- pass: `{"set":{"/actions/0/kind":"investigate","/actions/0/target":"{e:e1} 단계별 처리 기록","/actions/0/obtains":"단계별 소요 시간 분포","/actions/0/decides":"캐시 적용 단계 선택"}}` (report)

## STRUCT-010

- principle: 정보 역할의 분리 (role-separation)
- purpose: 표를 수치 비교용 열로 구성하고 데이터 셀에 설명 문장을 넣지 않음.
- applies to: report, table, markdown, html
- stage: static, severity: error, fixable: no
- scope: metric 열의 셀은 수치 또는 수치 참조 하나, label 열의 셀은 그 밖에 짧은 라벨만 허용하고 행의 셀 수와 열 수의 일치를 판정함.
- exclusions: 빈 셀은 값 없음으로 허용함. 고유명사 참조 하나로 된 셀은 라벨로 허용함.
- fail: `{"set":{"/tables/0/rows/0/cells/0":"이전 기간에는 처리 지연이 반복되어 별도 점검 필요함."}}` (report)
- pass: `{"set":{}}` (report)

## STRUCT-011

- principle: 정보 역할의 분리 (role-separation)
- purpose: 출처 상세와 링크 목록을 문서 끝에 둠.
- applies to: markdown, html
- stage: static, severity: error, fixable: no
- scope: 출처, 참고, 근거로 시작하는 H2 뒤에 다른 H2가 있는지 판정함.
- exclusions: none
- fail: `"## 1. 출처\n\n- 실행 기록\n\n## 2. 처리 성능\n"` (markdown)
- pass: `"## 1. 처리 성능\n\n## 2. 출처\n"` (markdown)

## STRUCT-012

- principle: 읽기 단위와 계층의 일치 (reading-unit)
- purpose: 문장 경계를 문장 요소 단위로 저장해 표시 화면에서 줄바꿈으로 드러냄.
- applies to: report, claim, condition, item, action, effect, status, summary, markdown, html
- stage: static, severity: error, fixable: yes
- scope: 한 문장 요소에 둘 이상의 문장이 있는 경우를 판정함. fix는 조건 목록처럼 배열인 필드만 요소로 나눔.
- exclusions: 소수점, 버전 번호, 번호 목록, URL, 괄호 안은 문장 경계로 보지 않음.
- fail: `"재시도 실행 제외. 야간 실행 기준"` (sentence)
- pass: `"버전 v1.2.3 기준 (평균 3.5초. 표본 기준)"` (sentence)

## STRUCT-013

- principle: 의미 보존 (meaning-preservation)
- purpose: 존재하지 않는 참조, 중복 ID, 순환 집계와 순환 계산, 끊어진 앵커, 흐름도의 끊긴 간선과 고립 노드와 순환을 거부함.
- applies to: report, markdown, html
- stage: static, severity: error, fixable: no
- scope: 모든 참조 필드와 문장 참조 토큰의 대상 존재와 종류, 전체 ID의 유일성, partOf와 계산 입력의 순환, 흐름도 안의 노드 ID 중복과 간선 끝점, 간선 없는 노드, 자기 간선과 중복 간선, 순환을 판정함. 링크가 주장을 입증하는지는 판정하지 않음.
- exclusions: none
- fail: `{"set":{"/findings/0/evidenceRefs":["m9"]}}` (report)
- pass: `{"set":{}}` (report)
