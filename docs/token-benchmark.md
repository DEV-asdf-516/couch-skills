# couch-skills 토큰 벤치마크

[token-audit.md](token-audit.md)에서 구현한 변경을 같은 합성 입력으로 변경 전 트리와 변경 후 트리에서 실행해 비교한 결과입니다. 오프라인 수치는 `tools/token-audit/bench.mjs`(3회 반복)에서, 실사용 수치는 `tools/token-audit/scan-toss.mjs`와 `tools/token-audit/scan-logs.mjs`에서, 탐침 수치는 승인받은 브라우저 에이전트 탐침 2회에서 옮겼습니다.

절감률은 측정한 양에만 적고 단위(바이트, 줄, 호출, 토큰)를 붙입니다. 바이트·줄은 세션이 읽거나 쓰는 CLI 입출력의 크기이며 Claude 토큰 수가 아닙니다. 같은 작업을 변경 전후로 돌린 실제 Claude 토큰 측정은 없으므로 토큰 절감률은 적지 않습니다.

## 측정 환경

| 항목 | 값 |
| --- | --- |
| 변경 전(base) | 공개 커밋 `d0063d0`을 `git archive`로 임시 폴더에 풀고, `couch-report/node_modules`는 작업 트리에서 복사, Rust 바이너리는 별도 `CARGO_TARGET_DIR`로 release 빌드 |
| 1차 변경(v1) | 2차 시작 시 작업 트리의 couch-toss release 빌드(1차 `due`). couch-toss 행에만 씁니다. |
| 변경 후(head, v2) | 이 작업 트리와 그 release 빌드 |
| 실행 환경 | macOS, Node.js 24, Rust release 빌드, 네트워크 사용 없음 |
| 입력 | 전부 합성. couch-report 위반 30·150건 보고서와 합성 렌더 결과, couch-prose 걸린 줄 0·5·40건 글, couch-review 바뀐 파일 112개 저장소와 상태 없는 저장소, couch-handover 세션 200개, couch-toss 합성 저장소와 리뷰어 답을 흉내 내는 가짜 `claude` |
| couch-toss 지적 크기 | 이 저장소의 실제 couch-toss 원장 26건의 p50 바이트(issue 382, fix 205, evidence 298)로 합성 지적을 만듦. 원문은 쓰지 않음 |
| 표본 | 시나리오마다 트리별 3회 실행(`--repeat 3`). 바이트·줄·호출은 3회 모두 같았고(`stable`), 시간은 중앙값입니다. |

바이트는 임시 폴더 경로 길이에 따라 달라집니다. 1차 문서의 couch-report 값(예: 15,911 B)과 이번 값(13,931 B)의 차이는 임시 폴더 경로가 달라서 생긴 것이고, 같은 실행 안의 base와 head는 같은 경로 길이를 씁니다.

couch-toss 시나리오는 임시 HOME, 가짜 `claude`만 든 PATH, 비운 환경 변수로 실행했습니다. 가짜 `claude`는 인자 수와 바이트만 기록하고 라운드마다 미리 정한 리뷰 답을 돌려줍니다. 실제 Claude, 브라우저, ChatGPT 요청은 시작되지 않았고, 가짜 외의 프로그램이 실행되지 않았음을 시나리오마다 확인했습니다.

## 결과

모든 행에서 결과가 같았습니다(`same`). 비교한 결과는 다음과 같습니다.

- couch-report: 수정 후 report.json과 `lint --json` 진단
- couch-prose: 걸린 규칙·줄·표현 목록
- couch-review: `db_query` 줄, build 종료 코드와 출력
- couch-handover: `list --format json` 출력. 텍스트 목록은 base 목록의 앞부분과 같습니다.
- couch-toss: 최종 결과, VERIFY 라운드 수, 해결 수

종료 코드도 트리끼리 같았습니다.

### couch-report

| 시나리오 | 호출 base → head | 바이트 base → head | 줄 base → head | 시간 ms base → head |
| --- | --- | --- | --- | --- |
| 수정 반복 1회, 위반 30건 | 3 → 1 | 13,931 → 2,232 (-84.0%) | 93 → 33 (-64.5%) | 696 → 240 |
| 수정 반복 1회, 위반 150건 | 3 → 1 | 37,070 → 5,695 (-84.6%) | 246 → 84 (-65.9%) | 772 → 246 |
| 렌더 결과 텍스트(결함 3개 × viewport 3 × theme 2 + INPUT 1) | 1 → 1 | 1,720 → 516 (-70.0%) | 20 → 6 (-70.0%) | 34 → 33 |

base는 SKILL.md 절차대로 lint, fix, lint를, head는 fix 한 번을 실행했습니다. 두 트리 모두 종료 코드 1(위반 남음)이었습니다. 수정 결과와 남은 진단이 같고, 렌더 텍스트는 head에서도 모든 규칙·viewport·theme을 적습니다.

### couch-prose

| 시나리오 | 호출 | 바이트 base → head | 줄 base → head | 시간 ms base → head |
| --- | --- | --- | --- | --- |
| `--rules` | 1 → 1 | 1,426 → 1,426 | 18 → 18 | 23 → 23 |
| 걸린 줄 0건 | 1 → 1 | 10 → 10 | 1 → 1 | 23 → 23 |
| 걸린 줄 5건 | 1 → 1 | 1,055 → 691 (-34.5%) | 6 → 7 | 23 → 22 |
| 걸린 줄 40건 | 1 → 1 | 8,367 → 4,713 (-43.7%) | 41 → 42 | 23 → 24 |

head는 규칙 설명 줄이 하나 늘어 줄 수는 1 늘었습니다. 걸린 규칙·줄·표현은 두 트리가 같습니다. `--rules`를 대화마다 한 번만 읽고 본문을 파일로 검사하는 절차 변경의 효과는 대화 길이에 따라 달라 이 벤치마크로는 재지 않았습니다.

### couch-review

| 시나리오 | 호출 base → head | 바이트 base → head | 줄 base → head | 시간 ms base → head |
| --- | --- | --- | --- | --- |
| 바뀐 파일 112개 plan | 1 → 1 | 4,475 → 2,830 (-36.8%) | 6 → 6 | 42 → 42 |
| 첫 게시(plan → remap → build) | 3 → 2 | 1,443 → 593 (-58.9%) | 24 → 7 | 204 → 150 |

base의 첫 게시는 plan이 시킨 remap이 실패한 뒤 build로 넘어갑니다. head는 plan이 바로 build를 안내합니다. `db_query` 줄과 build 결과는 같습니다. ToolSearch 한 번으로 도구를 불러오는 변경은 MCP 호출이라 이 벤치마크 밖입니다.

### couch-handover

| 시나리오 | 호출 | 바이트 base → head | 줄 base → head | 시간 ms base → head |
| --- | --- | --- | --- | --- |
| 세션 200개 `list` | 1 → 1 | 10,200 → 1,056 (-89.6%) | 200 → 21 | 14 → 15 |

head는 최근 20개와 `... 180 more (--limit <N> or --all)` 줄을 출력합니다. 20개는 base 목록의 앞 20개와 같고, JSON 출력은 바이트까지 같습니다.

### couch-toss 전체 경로

첫 VERIFY_FINDINGS를 출력한 `run`부터 최종 보고서까지 세션이 하는 모든 호출을 셉니다. `run`, 원장 읽기, `resolve`, `check`가 들어가고, 호출마다 세션이 쓰는 입력(명령과 stdin)과 받는 출력(stdout+stderr)을 셉니다.

base는 `due`가 없어 VERIFY마다 원장을 읽어야 합니다. 실사용 세션은 원장 전체를 `cat`하거나 다룰 지적 행만 `grep`했기 때문에 두 방식을 모두 쟀습니다. "재주입"은 각 호출의 입출력 바이트에 그 뒤 경로에 남은 호출 수를 곱해 더한 값입니다. 앞에서 받은 출력은 뒤의 모든 요청에서 다시 읽히므로, 경로 안에서 cache_read가 얼마나 쌓이는지를 바이트로 나타낸 대리 지표입니다.

| 시나리오 | 세션 호출 base(cat/grep) → v1 → v2 | 입출력 바이트 base cat / grep → v1 → v2 | 재주입 base cat / grep → v1 → v2 | 원장 읽기 base | 결과 |
| --- | --- | --- | --- | --- | --- |
| 정상(지적 3건, 다음 라운드 승인) | 8 → 7 → 7 | 6,160 / 6,069 → 6,209 → 6,002 | 21,563 / 21,017 → 21,506 → 20,264 | 1회 | COMPLETED |
| 다중 라운드(3 → 2 → 1 → 승인) | 19 → 16 → 16 | 15,381 / 12,273 → 12,351 → 11,145 | 131,030 / 111,199 → 99,842 → 89,411 | 3회 | COMPLETED |
| 대규모(30건 → 2건 재지적 → 승인) | 41 → 39 → 39 | 73,899 / 47,471 → 50,771 → 48,035 | 1,231,026 / 1,099,430 → 1,189,814 → 1,107,824 | 2회 | COMPLETED |
| 반복(같은 VERIFY를 한 번 더 요청) | 9 → 8 → 8 | 6,288 / 6,197 → 6,337 → 6,130 | 22,810 / 22,264 → 24,907 → 23,458 | 1회 | COMPLETED |
| 실패(2라운드 전송 결과 없음) | 8 → 7 → 7 | 6,382 / 6,291 → 6,431 → 6,224 | 21,563 / 21,017 → 21,506 → 20,264 | 1회 | BLOCKED |
| 재개(후속 세션 첫 VERIFY, 계산값) | 1 → 0 → 0 | 2,561 / 2,470 → 2,610 → 2,403 | - | 1회 | - |

- 표의 입출력 바이트로 보면 v2는 grep base보다 다중 라운드 -9.2%, 정상·반복·실패 -1.1%, 대규모 +1.2%이고, cat base보다 -35.0% ~ -2.5%입니다. v1은 grep base보다 0.6% ~ 7.0% 컸습니다. 출력 바이트만 보면 v2가 grep base보다 최대 3.5% 큽니다. `due`가 원장 grep 결과보다 크고, 줄어드는 쪽은 세션이 입력하는 원장 읽기 명령입니다.
- 재주입은 v2가 grep base보다 다중 라운드 -19.6%, 정상·실패 -3.6%, 대규모 +0.8%, 반복 +5.4%입니다. v1은 다중 라운드 말고는 모두 grep base보다 컸습니다(+2.3% ~ +11.9%).
- `due`의 이득은 VERIFY 라운드마다 원장을 읽는 순차 호출 1회를 없애는 데 있습니다. 바이트는 원장 행만 grep하는 세션과 비슷합니다.
- 반복 시나리오는 같은 액션을 다시 받을 때 `due`도 다시 받아 base보다 커집니다.
- 재개는 rotation을 실제로 일으키지 않았습니다. 각 바이너리가 출력한 액션으로 계산했고, 후속 프롬프트가 그 액션을 그대로 싣는다는 것은 소스와 `couch-toss/tests/continuation.rs`로 확인했습니다. CONTINUATION 문서는 세 트리가 같아 빼고 셌습니다. 후속 프롬프트에서 `due`를 빼면 328 B까지 줄지만, 교체 뒤 들어온 리뷰 답으로 CONTINUATION이 낡을 수 있어 넣지 않았습니다.
- 같은 실행에서 잰 base와 v2의 시간 중앙값은 비슷했습니다(정상 1,062~1,088 → 1,069 ms, 대규모 2,728~2,771 → 2,914 ms). v1은 다른 작업과 겹친 실행에서 재서 시간 비교에 쓰지 않습니다.

### couch-toss 실사용 VERIFY_FINDINGS 턴

`node tools/token-audit/scan-toss.mjs --until 2026-12-14T12:00:00Z`의 출력입니다. 서로 다른 작업이고 `due` 이후 표본은 한 세션의 2턴뿐이라 토큰 비교에는 쓰지 않습니다.

| 액션 | 턴 | 원장을 읽은 턴 | 원장 읽기가 그 요청의 유일한 도구 호출 | 원장 바이트 p50 | 액션 바이트 p50 | 턴당 요청 p50 | 요청당 cache_read p50 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| `due` 없음(base) | 9 | 9 | 9 / 9 | 3,350 | 297 | 8 | 135,362 |
| `due` 있음(v1) | 2 | 0 | - | - | 2,579 | 6 | 153,284 |

base의 원장 읽기는 9번 모두 다른 도구 호출 없이 혼자 요청 하나를 차지했습니다. 그러니 `due`로 없어지는 것은 VERIFY 턴마다 요청 1회입니다. 그 요청은 그 시점의 컨텍스트 전체를 다시 읽습니다(같은 턴들의 요청당 cache_read p50 135,362 토큰). 이 값은 추정이며 절감 실측이 아닙니다.

## 브라우저 에이전트 캐시 비교

### 탐침 2회(1차, 철회한 해석 포함)

사용자 승인(UD-002, 최대 3회) 중 2회를 썼습니다. 최소 탐침 에이전트, `claude-haiku-5-5`, 짧은 프롬프트, ChatGPT 접속 없음입니다.

| 플래그 | 첫 요청 캐시 상태 | cache_creation | cache_read | 합계 |
| --- | --- | --- | --- | --- |
| 변경 전(`couch-toss/src/chatgpt.rs:223-237`) | cold(cache_read 0) | 16,886 | 0 | 16,888 |
| `--strict-mcp-config --settings {"outputStyle":"default","disableAllHooks":true}` | warm(cache_read 4,970) | 2,703 | 4,970 | 7,675 |

1차 문서는 cache_creation이 16,886 → 2,703(-84.0%)으로 줄었다고 적었습니다. 그러나 앞 탐침은 cold, 뒤 탐침은 warm이라 이 감소에는 캐시 상태 차이가 섞여 있습니다. 그래서 이 주장은 철회합니다. 캐시 상태와 무관한 첫 요청 합계는 16,888 → 7,675 토큰이고, 표본은 1회씩입니다.

### 실사용 브라우저 자식(캐시 상태별)

`node tools/token-audit/scan-toss.mjs --until 2026-12-14T12:00:00Z`의 출력입니다. 첫 요청의 cache_read가 0이면 cold, 아니면 warm입니다. 미격리 세션은 1차 변경 전 리뷰들, 격리 세션은 1차 변경을 리뷰한 실제 런의 전송·수집 4회입니다.

| 설정, 첫 요청 캐시 | 세션 | 요청 p50 | 첫 요청 합계 p50 | cache_creation p50 | cache_read p50 | #2 합계 | #5 합계 | #10 합계 | MCP 지시문 바이트 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- | --- |
| 미격리, cold | 3 | 23 | 22,623 | 22,621 | 0 | 28,655 | 31,364 | 35,260 | 10,129 |
| 미격리, warm | 22 | 28 | 19,891 | 13,645 | 7,472 | 27,673 | 30,874 | 36,352 | 6,824 |
| 격리, warm | 4 | 27 | 13,602 | 6,089 | 7,511 | 19,612 | 22,358 | 26,777 | 1,135 |
| 격리, cold | 0 | - | - | - | - | - | - | - | - |

- 같은 warm 상태끼리 보면 첫 요청 합계 p50이 19,891 → 13,602 토큰이고, 같은 요청 순번(#2, #5, #10)에서도 8.1K ~ 9.6K 토큰 작습니다.
- 미격리 cold와 warm의 첫 요청 합계는 22,623과 19,891입니다. 캐시 상태는 주로 생성·조회의 배분을 바꿉니다(cache_creation 22,621 대 13,645). 그래서 cache_creation만 비교하면 캐시 효과를 격리 효과로 잘못 읽게 됩니다.
- 격리 cold 표본이 없어 cold끼리는 비교하지 못했습니다. 남은 탐침 1회로는 같은 조건의 cold·warm 짝을 만들 수 없어 쓰지 않았습니다.
- 세션마다 작업(전송, 수집, 라운드)이 달라 실행당 절감률은 적지 않습니다.

## 다시 실행하는 방법

저장소 루트에서 실행합니다. 변경 전 트리는 임시 폴더에 풀고 바이너리는 별도 target 폴더에 빌드합니다.

```bash
BASE=$(mktemp -d)
git archive d0063d0a6e475a93daeeae4f7245fac3b2a2fac0 | tar -x -C "$BASE"
cp -R couch-report/node_modules "$BASE/couch-report/node_modules"
CARGO_TARGET_DIR="$BASE/target" cargo build --release --locked --manifest-path "$BASE/couch-toss/Cargo.toml"
CARGO_TARGET_DIR="$BASE/target" cargo build --release --locked --manifest-path "$BASE/couch-handover/Cargo.toml"
cargo build --release --locked --manifest-path couch-toss/Cargo.toml
cargo build --release --locked --manifest-path couch-handover/Cargo.toml

node tools/token-audit/bench.mjs --base "$BASE" --head . \
  --handover-base "$BASE/target/release/couch-handover" --handover-head couch-handover/target/release/couch-handover \
  --toss-base "$BASE/target/release/couch-toss" --toss-head couch-toss/target/release/couch-toss --repeat 3
```

v1 행은 2차 작업 전 트리(1차 `due`)를 같은 방법으로 빌드해 `--toss-head`로 넘겨 얻었습니다. 그 트리는 커밋되지 않았으므로, 다른 개발자는 base와 v2 비교만 다시 낼 수 있습니다. `--json`을 붙이면 행마다 JSON으로 출력합니다.

실사용 로그 집계는 아래 명령으로 다시 냅니다. 두 도구 모두 네트워크와 LLM을 호출하지 않고, 출력에는 숫자와 그룹 이름만 나옵니다.

```bash
node tools/token-audit/scan-logs.mjs --since 2026-12-01 --until 2026-12-14T06:00:00Z
node tools/token-audit/scan-toss.mjs --until 2026-12-14T12:00:00Z
```

## 측정하지 않은 지표

- 변경 전후로 같은 작업을 돌린 실제 Claude 토큰 수와 캐시 생성·조회량. 바이트·줄 감소를 토큰 절감률로 바꿔 적지 않습니다.
- v2 `due`를 쓴 실제 ChatGPT 리뷰. 격리 플래그는 실제 리뷰 4회 전송에서 동작을 확인했습니다.
- 격리한 브라우저 자식의 cold 첫 요청.
- 세션 교체(rotation)를 실제로 일으킨 재개 경로. 재개 행은 계산값입니다.
- 스킬별 작업 성공률. 로그로는 구간마다 사용자 중단과 도구 오류 여부만 알 수 있습니다([token-audit.md](token-audit.md)의 구간 결과).

## 남은 개선 후보

- couch-toss 브라우저 프롬프트와 `--json-schema`의 출력 스키마 중복(1,509 B). 실제 전송으로만 검증할 수 있습니다.
- couch-toss 라운드마다 검사 5개 재실행(72분 리뷰 중 약 26분). 시간 비용이고 계약상 유지합니다.
- couch-toss 보고서(`report.txt`, 8,685 B) 전체 출력과 세션의 재출력.
- couch-toss check·resolve 호출 묶기(지적 30건 경로에서 resolve 32회).
- couch-handover AMBIGUOUS_SESSION 후보 목록 상한(후보 40개에 1,771 B). 실사용에서 관측되지 않았습니다.
- couch-report doctor의 ok 줄 생략.
