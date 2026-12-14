# couch-skills 토큰 감사 인수 검증

토큰 감사의 목표 문서(goal.md) §8 완료 기준 8개를 하나씩 따로 검증한 기록입니다. 기준마다 판정, 증거 파일과 위치, 재현 명령과 실행 결과, 미충족 사유와 남은 작업을 적습니다. 코드 리뷰 승인이나 전체 테스트 통과만으로는 PASS를 주지 않았습니다. 판정은 PASS(기준을 모두 충족), PARTIAL(일부 충족, 남은 일이 있음), FAIL(충족하지 못함)입니다.

조사 내용은 [token-audit.md](token-audit.md), 측정값은 [token-benchmark.md](token-benchmark.md)에 있습니다.

## 판정 요약

| 기준 | 내용 | 판정 |
| --- | --- | --- |
| 1 | 5개 스킬과 공용 모듈·훅·에이전트·MCP 연동을 감사하고 3절 항목별 결과를 기록 | PASS |
| 2 | 실사용 기준선 산출, 또는 계측 제한의 구체적 기록 | PARTIAL |
| 3 | 1차 후보와 새 발견의 동작·비용 경로·필요성을 소스와 재현으로 검증 | PARTIAL |
| 4 | 검증된 개선 구현, 개선 지표의 전후 입증, 토큰 미계측 시 절감률 미주장 | PASS |
| 5 | 정상·실패·재개·대규모에서 기능·검증 강도·품질·의미·무결성·권한·복구 회귀 없음 | PARTIAL |
| 6 | 저장소가 요구하는 전체 테스트 실행, 미실행 검사는 사유 기록 | PASS |
| 7 | 문서와 동작 일치, 계측·벤치마크를 다른 개발자가 재실행 가능 | PASS |
| 8 | 확인된 절감, 미검증 추정, 잔여 위험, 미해결 항목을 구분해 보고 | PASS |

## 기준 1. 감사 범위

판정: PASS

증거:
- [token-audit.md](token-audit.md)의 "실행 경로" 표는 스킬마다 정상, 오류, 대규모 입력, 반복 호출, 세션 재개 경로를 적습니다.
- 같은 문서의 "감사 매트릭스"는 3절 12개 영역 × 5개 스킬 60칸을 모두 채웠습니다. 근거는 [V] 23칸, [T] 16칸, [L] 8칸, [S] 18칸입니다(한 칸에 여러 개가 붙을 수 있음). 해당 없음은 모두 근거를 붙였습니다.
- 공용 모듈(couch-comments, couch-prose `rules.json`), 훅(couch-report, couch-toss), 에이전트(couch-toss 브라우저 자식), MCP 연동(couch-review claude-artifacts, 브라우저 자식 MCP 지시문), 설치본(심볼릭 링크, git이 무시하는 couch-toss 설치 파일)을 감사 대상에 넣었습니다.

재현:

```bash
node --test --test-name-pattern="audit matrix" tests/token-audit-docs.test.mjs
```

결과: 통과. 매트릭스가 12행 × 5칸이고 모든 해당 없음 칸에 근거가 있는지 검사합니다.

남은 일: [S]만 붙은 칸이 15개입니다. 대부분은 해당 없음 판정(설명 원문 대조, 고정 텍스트)이나 LLM 판단 영역(라우팅, 자동 수정 가능 여부)이라 기록만 했습니다. 내용은 기준 3에 적었습니다.

## 기준 2. 실사용 기준선

판정: PARTIAL

증거:
- [token-audit.md](token-audit.md)의 "조사 기준"과 "실사용 기준선"에는 관측 기간, Claude Code 버전, 모델, 표본 수, 누락 범위, 스킬별 구간·요청·토큰 4종의 합계와 mean/p50/p95, 도구 결과 바이트가 있습니다. 활성화 방식(slash·tool)과 CLI 하위 명령별 호출·오류·출력 크기는 `scan-logs.mjs` 출력에 있습니다.
- 2차에서 "구간 결과와 소요 시간"(사용자 중단, 도구 오류가 있는 구간, 초 mean/p50/p95)을 더했습니다.
- couch-toss 브라우저 자식과 VERIFY_FINDINGS 턴은 `scan-toss.mjs`로 따로 집계했습니다.
- 문서 숫자는 fixture(`tests/fixtures/token-audit/`)와 대조하는 테스트가 있습니다.

재현:

```bash
node tools/token-audit/scan-logs.mjs --since 2026-12-01 --until 2026-12-14T06:00:00Z
node tools/token-audit/scan-toss.mjs --until 2026-12-14T12:00:00Z
COUCH_TOKEN_AUDIT_REAL_LOGS=1 node --test tests/token-audit-docs.test.mjs
```

결과: 이 컴퓨터에서 9개 테스트 통과. 실제 로그를 다시 집계한 값이 fixture와 바이트까지 같습니다.

미충족 사유:
- 로그에 작업 성공 여부가 없어 §5-1의 성공·실패 횟수, 성공한 작업 1건당 토큰과 호출량을 내지 못했습니다. 중단과 도구 오류는 대리 지표일 뿐입니다.
- 실패·중단 구간이 쓴 토큰은 스킬별로 집계하지 않았습니다. couch-toss 72분 리뷰 한 건에서만 결과 없는 런의 비용을 따로 셌습니다.
- 스킬 버전은 로그에 없어 구분하지 못했습니다.

남은 일: 중단·오류 구간의 토큰 합계를 `scan-logs.mjs`에 더하는 일. 성공률은 스킬이 결과를 기록하지 않는 한 로그로 낼 수 없습니다.

## 기준 3. 후보 검증

판정: PARTIAL

증거:
- [token-audit.md](token-audit.md) "확인된 낭비"의 8개 항목은 모두 실행 결과([V])나 실사용 로그([L])를 근거로 듭니다.
- 1차의 couch-toss `due` 근거(합성 지적 60 B, 원장 전체 읽기 가정)는 2차에서 다시 쟀습니다. 실제 크기의 지적을 썼고, 전체 경로를 쟀고, base의 원장 읽기 방식 두 가지를 모두 쟀습니다.
- 브라우저 자식의 근거(탐침 cold 대 warm)도 2차에서 실사용 warm 대 warm 비교로 바꿨습니다.
- 소스로만 확인했던 칸 가운데 7개 영역을 재현 테스트로 바꿨습니다(`tests/token-audit-matrix.test.mjs`).
  - couch-report 중복 검증: fix 뒤 lint 진단이 같음, export가 렌더 전에 멈춤
  - couch-prose 재시도·캐시: 같은 입력은 같은 출력
  - 공유 규칙 사본 없음
  - 하위 에이전트 정의는 couch-toss뿐
  - couch-handover 오류 코드가 schema.md에서 grep으로 찾힘
  - AMBIGUOUS_SESSION 후보 목록에 상한 없음

재현:

```bash
node --test tests/token-audit-matrix.test.mjs tests/token-audit-toss.test.mjs tests/token-audit-scan.test.mjs
```

결과: 전체 테스트 실행(기준 6)에 들어 있고 통과했습니다.

미충족 사유: 아래 5개는 결정론적으로 재현할 수 없어 소스·설명 대조로만 남았습니다.
- 스킬 라우팅 겹침(LLM 판단, 실사용 동시 활성화 0회만 확인)
- couch-review MCP 결과 중계(MCP 없이는 재현 불가)
- couch-toss 프롬프트의 출력 스키마 중복(실제 전송 필요)
- check·resolve 묶기(실사용 호출 표본 부족)
- 자동 수정 가능 규칙 판단

남은 일: 출력 스키마 중복은 실제 리뷰 한 번으로 검증해야 합니다. 나머지는 기록만 합니다.

## 기준 4. 개선 구현과 전후 입증

판정: PASS

증거:
- 구현: [token-audit.md](token-audit.md) "구현한 변경". 2차 코드 변경은 `couch-toss/src/ledger.rs`(`DueFinding`), `couch-toss/src/run.rs`, `couch-toss/references/protocol.md`입니다.
- 전후 지표: [token-benchmark.md](token-benchmark.md) "결과".
  - 모든 스킬에서 호출·바이트·줄이 줄거나 같고 결과는 같습니다.
  - couch-toss 전체 경로(실제로 돌린 정상, 다중 라운드, 대규모, 반복, 실패)에서는 VERIFY 라운드마다 세션 호출이 1회 줄었습니다. 재개 행은 계산값이라 근거에 넣지 않습니다.
  - 재주입량은 다중 라운드에서 grep base 대비 -19.6%입니다.
  - v2는 모든 시나리오에서 v1보다 작습니다.
- 토큰 절감률은 어디에도 적지 않았습니다. 1차의 cache_creation -84.0%는 cold 대 warm 비교라 [token-benchmark.md](token-benchmark.md)에서 철회했습니다.

재현:

```bash
node tools/token-audit/bench.mjs --base "$BASE" --head . --handover-base "$BASE/target/release/couch-handover" --handover-head couch-handover/target/release/couch-handover --toss-base "$BASE/target/release/couch-toss" --toss-head couch-toss/target/release/couch-toss --repeat 3
```

(`$BASE` 준비는 [token-benchmark.md](token-benchmark.md) "다시 실행하는 방법")

결과: 문서의 값은 이 명령의 3회 반복 출력입니다. 바이트·줄·호출은 3회 모두 같았습니다.

한계: `due`는 grep만 하는 base 세션과 비교하면 입출력 바이트가 비슷하고(-9.2% ~ +1.2%) 반복 시나리오의 재주입은 +5.4%입니다. 이득은 요청 수 감소이고, 그 요청이 실제로 아끼는 토큰은 추정값(요청당 cache_read p50 135,362)으로만 적었습니다.

## 기준 5. 회귀 없음

판정: PARTIAL

증거:
- 결과 동등성: `bench.mjs`의 `same`이 모든 행에서 참입니다.
  - couch-report: 수정 결과 report.json과 남은 진단
  - couch-prose: 걸린 규칙·줄·표현
  - couch-review: `db_query`와 build 결과
  - couch-handover: JSON 목록과 텍스트 목록 앞부분
  - couch-toss: 정상, 다중 라운드, 대규모, 반복, 실패의 최종 결과·라운드·해결 수
- 종료 코드도 트리끼리 같습니다.
- couch-toss 계약: 승인·반박·복구·무진전·한도·rotation 테스트는 Rust 테스트로 확인합니다(`couch-toss/tests/review_loop.rs`, `rotation.rs`, `continuation.rs`, `exchange.rs`).
- 2차에서 넣은 테스트는 세 가지입니다.
  - `due` 행에 `status`·`evidence`·null 칸이 없음
  - 후속 세션 프롬프트가 `due`가 든 액션을 그대로 실음
  - `due` 없는 이전 턴 헤더도 읽힘
- 무진전 판정: 처리한 지적은 바로 `due`에서 빠지므로(`resolve`가 `work_round`를 현재 라운드로 올림) 행 내용 때문에 판정이 달라지지 않는다고 소스로 확인했습니다. 행이 든 VERIFY_FINDINGS를 거치는 무진전 테스트는 따로 없고, `two_turns_without_progress_in_a_row_end_the_run_and_rotations_have_limits`는 통과합니다.
- 모델, effort, 도구 목록, 검사 단계, 권한, 요청 ID, 중복 전송 기록은 바꾸지 않았습니다.

재현: 기준 6의 명령.

미충족 사유:
- 재개 경로는 Rust rotation 테스트와 계산값으로만 확인했습니다. 벤치마크에서 rotation을 실제로 일으키지는 않았습니다.
- v2는 실제 ChatGPT 리뷰로 돌려 보지 않았습니다.
- 세션이 `due`의 evidence 없이도 재지적을 같은 품질로 판단하는지는 LLM 판단이라 결정론적으로 확인할 수 없습니다.
- 스킬이 실행하는 `couch-toss/bin/couch-toss`는 아직 v2가 아닙니다.

남은 일: 설치 파일을 다시 빌드·설치한 뒤 실제 리뷰 한 번(사용자 승인 필요).

## 기준 6. 전체 테스트

판정: PASS

HEAD(`a722184`)를 풀고 작업 트리 diff를 적용한 뒤 미추적 파일(`docs/`, `tools/`, `tests/` 새 파일과 fixture)을 복사한 깨끗한 폴더에서 실행했습니다. `couch-report/node_modules`만 작업 트리에서 복사했습니다.

| 검사 | 명령 | 결과 |
| --- | --- | --- |
| 루트 | `npm test` | 60개 중 통과 58, 건너뜀 2, 실패 0(81초) |
| couch-prose | `node --test couch-prose/tests/*.test.mjs` | 16개 통과 |
| couch-report | `npm --prefix couch-report test` | 159개 통과 |
| couch-report lint | `npm --prefix couch-report run lint` | 종료 코드 0 |
| couch-handover | `cargo test --locked --manifest-path couch-handover/Cargo.toml` | 154개 통과 |
| couch-toss | `cargo test --locked --manifest-path couch-toss/Cargo.toml` | 152개 통과(456초) |
| clippy | 두 크레이트에서 `cargo clippy --locked --all-targets -- -D warnings` | 두 크레이트 경고 0 |
| rustfmt | 두 크레이트에서 `cargo fmt --check` | 두 크레이트 차이 없음 |

건너뛴 검사: 실제 로그를 다시 집계하는 테스트 2개는 `COUCH_TOKEN_AUDIT_REAL_LOGS=1`일 때만 돕니다. 로컬 로그가 없는 환경에서도 전체 테스트가 돌게 하려는 것이고, 이 컴퓨터에서 따로 실행해 통과했습니다(기준 2).

## 기준 7. 문서 일치와 재실행

판정: PASS

증거:
- 바뀐 동작과 문서를 맞췄습니다.
  - `couch-toss/references/protocol.md`의 `due` 필드
  - `couch-toss/SKILL.md`의 VERIFY_FINDINGS 절차
  - README의 토큰 감사 절(`scan-toss.mjs`, `--repeat`, 이 문서)
- `tests/token-audit-docs.test.mjs`가 문서 절 구성, 개인 정보 없음, 실사용 숫자와 fixture의 일치, 스킬 문서의 바뀐 문구를 검사합니다.
- 다시 실행하는 방법을 문서에 적힌 그대로 깨끗한 폴더에서 실행했습니다. `git archive d0063d0`, base 빌드, head 빌드, `bench.mjs`를 차례로 돌렸습니다.

재현: 기준 6의 깨끗한 폴더에서 [token-benchmark.md](token-benchmark.md) "다시 실행하는 방법"의 명령(`--repeat` 없이)

결과: 모든 단계가 종료 코드 0이고, bench 38행 모두 건너뜀·실패 없이 결과가 같았습니다(`same`).

한계:
- v1 행은 커밋되지 않은 중간 트리라 다른 개발자가 다시 낼 수 없습니다(문서에 밝힘).
- 실사용 로그 수치는 이 컴퓨터의 로그에서만 다시 낼 수 있습니다. 다른 개발자는 자기 로그로 같은 도구를 돌릴 수 있습니다.

## 기준 8. 구분 보고

판정: PASS

증거:
- 확인된 절감: [token-audit.md](token-audit.md) "확인된 낭비", [token-benchmark.md](token-benchmark.md) "결과"
- 미검증 추정: [token-audit.md](token-audit.md) "미검증 후보", 벤치마크의 계산값(재개)과 추정값(없어진 요청의 cache_read) 표시
- 철회한 주장: 브라우저 자식 cache_creation -84.0%
- 잔여 위험: "토큰 외 결함"(설치 파일 불일치, 72분 리뷰의 두 결함), "한계"
- 미해결 항목: "남은 개선 후보", "측정하지 않은 지표", 이 문서의 기준 2·3·5 남은 일

재현: 문서 확인.

## 검증 환경

| 항목 | 값 |
| --- | --- |
| HEAD | `a722184`와 커밋되지 않은 작업 트리(1차·2차 변경) |
| 실행 환경 | macOS, Node.js 24.22.1, rustc 1.100.1, release·debug 빌드 |
| 외부 호출 | 없음. ChatGPT 전송, 브라우저 실행, 추가 탐침은 하지 않았습니다. |
| 커밋·배포 | 하지 않았습니다. |
