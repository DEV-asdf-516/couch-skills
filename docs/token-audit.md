# couch-skills 토큰 감사

couch-skills 다섯 스킬(couch-report, couch-prose, couch-handover, couch-review, couch-toss)의 프롬프트, CLI 출력, 도구 호출, 컨텍스트 관리, 에이전트 구조를 조사한 기록입니다. 변경 전후 측정값은 [token-benchmark.md](token-benchmark.md), goal.md §8 완료 기준별 판정은 [token-acceptance.md](token-acceptance.md)에 있습니다.

2차 보완에서 다음을 다시 확인했습니다. couch-toss의 `due`를 첫 VERIFY_FINDINGS부터 최종 보고서까지 전체 경로로 다시 재고 줄였습니다. 브라우저 자식의 캐시 비교를 cold와 warm으로 나눴고, 1차의 cache_creation -84.0%는 철회했습니다. 72분 걸린 실제 리뷰의 바이너리, 격리 플래그, 실패 원인을 로그로 확인했습니다. 감사 매트릭스의 소스 확인 항목도 재현 테스트로 바꿨습니다.

이 문서에는 집계값, 합성 예시, 저장소 기준 상대 경로만 적습니다. 실제 로그의 원문, 다른 프로젝트 이름, 세션 ID는 적지 않습니다.

## 조사 기준

| 항목 | 값 |
| --- | --- |
| 1차 감사 기준 커밋 | `46dc785` |
| 조사 시작 시 HEAD | `d0063d0` |
| 변경 전 비교 트리 | `d0063d0`. 측정 당시에는 여기에 이번 작업과 무관한 미커밋 파일 2개(문서 1개, `couch-report/assets/report.css` 한 줄)를 더한 스냅샷을 썼고, 두 트리의 벤치마크 출력이 같은 것을 확인했습니다. |
| 설치본 | 설치된 couch 스킬 다섯 개 모두 이 저장소 작업 트리를 가리키는 심볼릭 링크입니다. 설치본과 저장소 내용은 같습니다. |
| 설치본 차이 | PATH의 couch-handover 바이너리는 0.1.0, 소스는 0.1.1입니다(차이는 `couch-handover/src/adapters/claude.rs` 한 줄). |
| Claude Code | 2.1.346 |
| 로그에 나온 모델 | 메인 세션 `claude-opus-5-5`(일부 `claude-fable-5-2`), couch-toss 브라우저 에이전트 `claude-haiku-5-5` |
| 관측 기간 | 기준선 기간 2026-12-01 ~ 2026-12-14(`--since 2026-12-01 --until 2026-12-14T06:00:00Z`), 전체 이력 2026-08-11 ~ 2026-12-14 |
| 표본 | 로그 파일 전체 이력 1,695개(세션 1,140개), 기준선 기간 633개(세션 316개), 깨진 줄 0개. 파일·세션은 관측 기간 안에 기록이 하나 이상 있는 것만 센 값입니다. 기준선 기간의 고유 API 요청 33,898건(use 30,688, dev 2,842, agent 368), 전체 이력 86,807건 |
| Claude Code 버전 | 기준선 기간 12개(2.1.330 ~ 2.1.346), 전체 이력 31개(2.1.227 ~ 2.1.346) |
| 누락 범위 | 로컬에 남은 로그만 읽었으므로 2026-08-11 이전과 지워진 세션은 없습니다. 스킬 버전은 로그에 기록되지 않아 구분하지 못했습니다. |
| 실행 환경 | macOS, Node.js 24, Rust release 빌드 |
| 2차 보완 시작 시 HEAD | `a722184`. 1차 변경은 커밋되지 않은 작업 트리에 있습니다. |
| 2차 비교 바이너리 | base는 `d0063d0`의 release 빌드, v1은 2차 시작 시 작업 트리(1차 `due`)의 release 빌드(sha256 `b742ddce3c08`), v2는 이번 변경의 release 빌드입니다. 벤치마크에는 바이너리 경로를 직접 넘겼습니다. |
| 설치된 couch-toss | 스킬이 실행하는 `couch-toss/bin/couch-toss`는 git이 무시하는 파일이고, 리뷰 도중 손으로 두 번 복사됐습니다(sha256 `8e62dd718a8a`). 이 파일은 v2를 담지 않으며 이번 작업에서 덮어쓰지 않았습니다. |
| 2차 실사용 로그 범위 | 브라우저 자식과 VERIFY_FINDINGS 턴은 `--until 2026-12-14T12:00:00Z`로 고정해 다시 셉니다. 1차 기준선(`--until 2026-12-14T06:00:00Z`)은 바꾸지 않았습니다. |

로그 계약은 다음과 같이 확인했습니다.

- API 요청 하나가 콘텐츠 블록마다 한 줄씩 여러 줄로 기록되고, 그 줄들은 같은 `requestId`·`message.id`를 가집니다. 기준선 기간에서 합쳐진 줄이 40,912개, 전체 이력에서 98,208개입니다. 그래서 요청 단위로 한 번만 세고 토큰은 줄 중 가장 큰 값을 씁니다.
- 재개한 세션은 이전 줄을 새 파일에 복사합니다. `uuid`로 중복 줄을 기준선 기간 815개, 전체 이력 2,010개 걸렀습니다. 걸러 낸 줄의 요청과 토큰은 다시 세지 않고, 복사된 프롬프트 뒤에 이어진 새 요청은 원래 턴에 붙입니다.
- 한 턴에서 스킬 둘 이상이 활성화되면 그 턴은 shared 항목으로 따로 셉니다. 활성화 이전의 같은 턴 요청은 pre-activation으로 분리합니다.
- 사용량 화면의 비율(couch-report 2%, couch-prose 1%, couch-handover 1%)은 계산식을 알 수 없어 재현하지 않았고 추정하지도 않았습니다.

## 실행 경로

| 스킬 | 정상 경로 | 오류 경로 | 대규모 입력 | 반복 호출 | 세션 재개 |
| --- | --- | --- | --- | --- | --- |
| couch-report | init → report.json 작성 → freeze → lint/fix 반복 → export → 전달 | 스키마 오류는 fix가 고치지 않고 바로 반환, export는 lint 실패 시 렌더 전에 멈춤, 렌더 검사 미완료는 exit 2 | 위반 80개 초과 시 진단 80줄 + `... N more` | fix 반복마다 lint 결과 전체 출력 | 훅이 미전달 보고서를 Stop 때 알림 |
| couch-prose | `--rules` 읽기 → 초안 작성 → check → 고치기 반복 | 사용법 오류 exit 2 | 걸린 줄 상한 없음 | 반복마다 본문 전체를 다시 넘김(변경 전) | 해당 없음(상태 없음) |
| couch-handover | 현재 세션 또는 지정 세션을 파일로 내보내기, stderr에 경로·형식만 | 세션을 못 찾으면 후보 또는 `list` 결과를 보여 줌 | `list`가 모든 세션을 출력(변경 전) | 같은 명령 재실행 | `--session`으로 지정 |
| couch-review | plan → db_query → remap → db_write → build → publish_files → published | 첫 게시에서 plan이 시킨 remap이 `latest-snap.txt` 없음으로 실패(변경 전) | 바뀐 경로 전체를 한 줄에 출력(변경 전) | 코드를 고친 턴마다 다시 올리기 | 상태 파일로 이어 감 |
| couch-toss | run → DEFINE_SCOPE → RUN_CHECKS → 브라우저 에이전트로 전송·수집 → VERIFY_FINDINGS(`due` 행 포함) → resolve 반복 → RUN_CHECKS → 재전송 → … → APPROVE → 최종 게이트 → 보고서 | 브라우저 결과가 없으면 BLOCKED 보고서로 멈춤 | 원장에 해결된 행이 쌓이고 재지적 행이 `due`에 다시 실림 | 진전 없는 반복은 차단 | 세션 교체 시 후속 세션 프롬프트(`due`가 든 액션)와 CONTINUATION 문서(교체 시점의 미해결 지적 전체)로 이어 감 |

## 실사용 기준선

`tools/token-audit/scan-logs.mjs`가 낸 기준선 기간(2026-12-01 ~ 2026-12-14T06:00Z)의 값입니다. 스킬 활성화 이후 요청만 구간에 넣었고, 활성화 요청과 그 앞 요청은 pre-activation으로 뺐습니다. use는 couch-skills 저장소 밖 세션, dev는 저장소 안 세션, agent는 couch-toss 브라우저 에이전트 세션입니다.

| 스킬 | 버킷 | 구간 | 요청 | output | cache_creation | cache_read | 구간당 cache_read p50 | 구간당 도구 결과 바이트 p50 |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| couch-review | use | 103 | 1,416 | 928,533 | 5,645,292 | 262,332,098 | 1,521,027 | 12,653 |
| couch-report | use | 7 | 68 | 113,692 | 407,037 | 9,856,944 | 1,195,162 | 25,060 |
| couch-prose | use | 11 | 149 | 342,853 | 1,350,493 | 22,130,117 | 597,951 | 3,066 |
| couch-handover | use | 14 | 47 | 15,681 | 557,084 | 7,908,256 | 482,722 | 429 |
| couch-toss 메인 세션 | use | 13 | 105 | 29,973 | 316,320 | 5,861,429 | 334,719 | 2,733 |
| couch-toss 브라우저 에이전트 | agent | 12 | 65 | 17,931 | 34,043 | 3,074,333 | 238,300 | 14,838 |
| 둘 이상의 스킬이 켜진 턴 | dev | 8 | 506 | 983,493 | 3,018,040 | 134,813,994 | 810,478 | 74,859 |
| 스킬이 켜지지 않은 구간 | use | 1,206 | 27,611 | - | - | - | - | - |

저장소 안(dev) 세션은 개발 작업이라 스킬별 사용 기준선에서 뺐습니다. 둘 이상의 스킬이 켜진 턴은 모두 dev 세션에서만 나왔습니다. `-`는 이 표에 옮기지 않은 칸입니다.

전체 이력(2026-08-11 이후)에서는 couch-review use가 구간 424개, 요청 4,534건, output 2,925,129, cache_read 879,648,757이고, 나머지 스킬의 use 행은 기준선 기간과 같은 값입니다.

비용은 왕복 횟수와 쌓인 컨텍스트의 곱(구간당 cache_read p50 0.2~1.5 M)이 가장 크고, 그다음이 output 토큰입니다. CLI 출력 자체는 작습니다(하위 명령별 p50 5 B ~ 3.3 KB, 한 번 실행된 couch-handover `list`만 8.9 KB). Bash 명령 하나에 CLI 호출이 여럿이면 호출 수는 하위 명령마다 세고, 명령 전체의 결과 크기와 오류는 나눌 수 없으므로 `multi-call` 공유 항목에 한 번만 기록합니다. CLI 호출은 셸을 해석하지 않고 정해진 형태만 글자 단위로 찾습니다. 맨 앞 `NAME=value` 대입과 `time`·`exec`·`command`·`nohup`·옵션 없는 `env`·`nice -n N`·`timeout N` 뒤의 CLI, 따옴표 밖의 `$(...)`·백틱, `bash`·`sh`·`zsh -c`의 스크립트, 같은 명령에서 대입한 따옴표 밖 `$NAME`, 값이 couch-handover·couch-toss 바이너리 한 단어인 `"$NAME"`만 셉니다. 따옴표나 heredoc 안의 글, 큰따옴표 안의 명령 치환, 옵션 붙은 `env`, 값이 여러 단어인 따옴표 변수, `eval`, 셸 함수, 다른 스크립트를 거친 호출은 세지 않으므로 그만큼 CLI 호출 수와 CLI로 시작한 구간이 적게 잡힐 수 있습니다. 그래서 개선은 왕복 횟수와 반복 출력, 다시 읽기를 줄이는 쪽에 맞췄습니다.

같은 집계는 아래 명령으로 다시 낼 수 있습니다. 출력에는 스킬 이름, 버킷, 모델 ID, 도구 이름, CLI 하위 명령, 숫자만 나옵니다.

```bash
node tools/token-audit/scan-logs.mjs --since 2026-12-01 --until 2026-12-14T06:00:00Z --json
node tools/token-audit/scan-logs.mjs --until 2026-12-14T06:00:00Z --json
```

첫 명령이 기준선 기간, 둘째가 전체 이력입니다. `--until`을 고정하면 토큰과 요청 행은 로그가 계속 쌓여도 같은 값이 나옵니다. 다만 나중에 재개한 세션이 기간 안의 기록을 새 파일로 복사해 오면 파일·세션 수는 늘 수 있으므로, 파일·세션 수는 위 값을 낸 실행 시점의 값입니다. 위 값은 두 명령의 출력을 그대로 옮긴 것입니다.

## 구간 결과와 소요 시간

같은 기준선 기간에서 `scan-logs.mjs`가 2차에 추가로 내는 값입니다. 로그에는 작업 성공 여부가 기록되지 않아 성공률은 내지 못했습니다. 대신 사용자 중단(`[Request interrupted by user`로 시작하는 다음 프롬프트), 도구 오류(`is_error` 결과)가 하나 이상 있는 구간, 활성화부터 구간 마지막 요청이 기록된 시각까지의 초를 셉니다. 마지막 요청 뒤의 도구 실행 시간은 들어가지 않아 실제 시간의 하한입니다.

| 스킬 | 버킷 | 구간 | 사용자 중단 | 도구 오류가 있는 구간 | 초 mean / p50 / p95 |
| --- | --- | --- | --- | --- | --- |
| couch-review | use | 103 | 2 | 27 | 2753.4 / 66 / 733 |
| couch-report | use | 7 | 0 | 3 | 144 / 127 / 309 |
| couch-prose | use | 11 | 0 | 2 | 385.3 / 55 / 2676 |
| couch-handover | use | 14 | 0 | 1 | 108.5 / 12 / 1304 |
| couch-toss 메인 세션 | use | 13 | 0 | 3 | 42.8 / 35 / 145 |
| couch-toss 브라우저 에이전트 | agent | 12 | 0 | 4 | 15.3 / 13 / 35 |

도구 오류는 실패한 검사나 고친 뒤 다시 돌린 명령도 포함하므로 작업 실패와 같지 않습니다. couch-review의 mean은 몇 구간이 오래 열려 있던 탓에 p95보다 큽니다. couch-toss 메인 세션의 시간은 `run`을 백그라운드로 넘긴 뒤 턴을 끝내므로 리뷰 전체 시간이 아닙니다. 실제 리뷰 한 건의 시간은 아래 재검증 절에 있습니다.

## couch-toss 실제 리뷰 재검증

1차 변경을 리뷰한 실제 couch-toss 실행(약 72분)을 로그와 실행 기록으로 다시 확인했습니다. 시각은 UTC이고, 세션·런 식별자와 채팅 주소는 적지 않습니다.

| 시각 | 일 | 근거 |
| --- | --- | --- |
| 10:06 ~ 10:13 | 첫 런 시작, 범위 확정, 검사 5개 실행(약 6.7분) | 메인 세션 도구 호출 시각 |
| 10:13 ~ 10:17 | 첫 전송. 브라우저 자식이 다른 모델 항목의 "사용 한도" 표시를 LIMIT_NOTICE로 읽고 멈춤(BLOCKED) | 실패 보고서, 자식 세션 기록 |
| 10:21 ~ 10:26 | 에이전트 규칙의 LIMIT_NOTICE 조건을 좁히고 release 빌드를 `couch-toss/bin/couch-toss`에 손으로 복사 | 메인 세션 도구 호출 |
| 10:26 ~ 10:32 | 다시 전송해 지적 3건이 든 답을 받았지만, 보내지 않은 이전 시도의 라벨이 남아 MODEL_NOT_VERIFIED로 답을 버림(FAILED) | 실패 보고서, `couch-toss/src/exchange.rs` 수정 |
| 10:34 ~ 10:39 | 라벨 병합을 고치고 회귀 테스트를 넣은 뒤 다시 복사 | `couch-toss/tests/exchange.rs`의 `a_send_that_did_not_go_out_leaves_no_label_for_the_next_send` |
| 10:39 ~ 11:18 | 새 런에서 3라운드(지적 3 → 2 → 승인). 라운드마다 검사 5개 약 6.3분, 전송·수집 3.4~4.8분 | 성공 보고서, 도구 호출 시각 |

- 바이너리: 스킬 경로는 저장소의 `couch-toss`를 가리키는 심볼릭 링크이고, 실행 파일은 git이 무시하는 `couch-toss/bin/couch-toss`입니다. 리뷰 도중 두 번 덮어썼고, 그 뒤 소스가 바뀌어 지금 이 파일(sha256 `8e62dd718a8a`)은 소스 release 빌드와 다릅니다.
- 격리 플래그: 브라우저 자식 6개 중 처음 2개에는 출력 스타일 지시, 훅 결과, 10 KB 안팎의 MCP 지시문 첨부가 있고, 나머지 4개에는 없습니다. 첨부 종류로 판단하면 첫 두 전송은 격리 플래그가 없는 예전 설치본으로 실행됐습니다(첨부 종류에서 추론, 실행 인자는 로그에 남지 않음).
- 실패 원인: 두 실패 모두 격리 플래그와 무관합니다. LIMIT_NOTICE 오탐은 플래그 없는 자식에서, 라벨 결함은 플래그가 있는 첫 자식에서 일어났고, 그 자식의 StructuredOutput은 `status: DONE`, `sent: 1`로 전송에 성공했습니다.
- 비용: 메인 세션은 리뷰 동안 요청 114건, output 52,673, cache_creation 167,026, cache_read 14,077,006 토큰입니다. 그중 결과 없이 끝난 첫 런이 요청 53건, cache_read 4,504,158입니다. 브라우저 자식은 6세션 요청 149건, cache_read 4,519,856이고 그중 첫 런이 64건, 2,022,710입니다.
- 시간: 72분 중 검사 재실행이 약 26분, 전송·수집 5회가 약 23분, 두 실패의 진단·수정이 약 16분, 지적 수정이 약 6분입니다. 라운드마다 검사 5개를 다시 돌리는 것은 리뷰 대상 상태를 증명하는 계약이라 바꾸지 않았습니다.

## 감사 매트릭스

근거 표시는 다음과 같습니다. [V]는 실행해서 확인, [T]는 결정론적 회귀 테스트(`tests/token-audit-matrix.test.mjs`, `tests/token-audit-bench.test.mjs`, couch-toss Rust 테스트), [L]은 실사용 로그 집계(`tools/token-audit/scan-logs.mjs`, `tools/token-audit/scan-toss.mjs`), [S]는 소스만 확인한 항목이며 사유를 같이 적었습니다. 줄 번호는 변경 전 트리 기준입니다.

| 영역 | couch-report | couch-prose | couch-handover | couch-review | couch-toss |
| --- | --- | --- | --- | --- | --- |
| Prompt bloat | SKILL.md 2,964 B, 참조 문서는 필요할 때만 읽음. 생성 문서 `references/rules.md`(37,649 B)는 SKILL.md가 부르지 않음. 낮음 [V][T] | SKILL.md 짧음. 낮음 [V] | SKILL.md 짧음. `references/schema.md` 34,593 B에서 오류 코드마다 표 한 줄(400 B 미만)이라 grep으로 찾을 수 있음 [T]. 전체 로그에서 이 파일 경로가 들어간 도구 호출은 사용 세션 0건, 개발 세션 43건(읽기·수정 포함)으로 일회성 조회 결과입니다 [L]. 사용 근거가 없어 바꾸지 않음 | SKILL.md 4.7 KB. 낮음 [V] | 브라우저 프롬프트 7,324 B에 `--json-schema`로도 넘기는 출력 스키마 1,509 B가 중복 [V]. 지우는 효과는 실제 전송으로만 검증할 수 있음 [S] |
| Over-triggering | 설명의 "기존 문서 교정"이 couch-prose와 겹침. 기준선 기간 사용 세션에서 두 스킬이 같은 턴에 켜진 적 0회 [L]. 라우팅은 LLM 판단이라 재현 테스트 불가 [S] | couch-report와 겹치는 범위는 설명에 나눠 적혀 있음. 동시 활성화 0회 [L] | 해당 없음: 명시 호출·내보내기 요청에만 쓰도록 설명이 한정됨(설명 원문 대조) [S] | 해당 없음: 트리거 문구가 리뷰 페이지 요청으로 한정됨(설명 원문 대조) [S] | 해당 없음: `/couch-toss` 인자나 ChatGPT 리뷰 요청으로만 시작(설명 원문 대조) [S] |
| Context pollution | lint가 줄마다 절대 경로 반복. 30건 3.9~5.2 KB, 150건 11.8 KB [V] | 걸린 줄마다 규칙 설명 반복. 40건 5,239 B 중 3,831 B(73%) [V] | `list`가 상한 없이 출력. 이 컴퓨터에서 3,578줄, 429,680 B [V] | plan이 바뀐 경로를 모두 출력. 112개에서 6,055 B [V] | VERIFY_FINDINGS마다 원장을 읽음: `due` 이전 실사용 9턴 모두 읽었고 p50 3,350 B, 9번 모두 그 요청의 유일한 도구 호출 [L] |
| Context amplification | fix가 고친 내용을 알리지 않아 report.json을 다시 읽을 수 있음. 변경 후 `fix: applied <N> edit(s)` 한 줄 [V] | 반복마다 본문 전체를 stdin으로 다시 넘김. 51줄 글에서 회당 4.4 KB [V] | 내보낸 원문은 `--stdout` 금지로 컨텍스트에 돌아오지 않음 [V] | MCP 결과를 `id version side line path`로 옮겨 적는 단계는 MCP→디스크 연결이 없어 오프라인 재현 불가 [S] | v1 `due`가 세션 자신의 evidence, 항상 같은 `status`, null 칸을 다시 실음. v2에서 제거 [T][V]. 후속 세션 프롬프트의 `due`는 CONTINUATION의 지적과 겹치지만, 교체 뒤 들어온 리뷰 답으로 CONTINUATION이 낡을 수 있어 남김 [S] |
| Tool-call overhead | 반복마다 lint, fix, lint 세 번 호출 [V] | `--rules`를 호출마다 실행 [V] | 해당 없음: 명령 한 번 [V] | ToolSearch가 턴당 두 번(10턴), 50세션 중 14세션에서 2회 이상 [L] | check·resolve가 검사·지적마다 한 번씩: 지적 30건 경로에서 resolve 32회(30건 + 재지적 2건) 포함 세션 호출 39회 [V] |
| Redundant validation | fix 출력의 진단과 뒤이은 lint 진단이 같음, export는 렌더 전에 lint로 멈춤 [T] | 해당 없음: 검사 한 번, 같은 입력은 같은 출력 [T] | 해당 없음: 검사 단계가 없음(내보내기 한 번) [S] | 해당 없음: build가 변경 없으면 건너뜀 [V] | 해당 없음: 진전 없는 턴 2회와 라운드 한도에서 멈춤 [T] |
| Agent overhead | 해당 없음: 하위 에이전트 정의 없음 [T] | 해당 없음: 하위 에이전트 정의 없음 [T] | 해당 없음: 하위 에이전트 정의 없음 [T] | 해당 없음: 하위 에이전트 정의 없음 [T] | 브라우저 자식이 사용자 출력 스타일, 훅, 다른 MCP 지시문까지 읽음. 같은 warm 상태에서 첫 요청 총입력 p50 19,891 → 13,602 토큰 [L] |
| Cache efficiency | 해당 없음: 스킬 텍스트가 고정 파일 [S] | 해당 없음: `--rules` 출력이 매번 같은 바이트 [T] | 해당 없음: 고정 텍스트 [S] | 해당 없음: 고정 텍스트 [S] | 전송마다 새 자식 프로세스. 실사용 29세션 중 cold 3, warm 26. 격리한 cold 표본은 없음 [L]. 세션 재사용은 금지 조건이라 검토만 [S] |
| Deterministic offloading | 기계적 수정은 이미 fix가 함 [V] | 10개 규칙 중 위험 낮게 자동 수정할 수 있는 것은 2개뿐. 규칙 의미 판단이라 재현 테스트 대상이 아님 [S] | 이미 결정론적 [S] | remap·secret 후보는 이미 스크립트가 함 [S] | 원장·증거·증분 패치를 이미 코드가 계산 [S] |
| Output verbosity | 렌더 결함이 viewport×theme마다 반복, 변경 후 묶어도 규칙·viewport·theme을 모두 적음 [V]. doctor가 ok 줄 20개(약 1.1 KB) [V] | 위 Context pollution과 같음 | 정상 stderr 100~170 B. AMBIGUOUS_SESSION 후보 목록에 상한 없음: 5개 300 B, 40개 1,771 B, 한 줄 [T] | 위 Context pollution과 같음 | 훅은 거부할 때만 출력 [V] |
| Retry / recovery | 훅은 거부 때만 5줄·4 KB 이하로 출력 [V] | 남긴 예외가 반복마다 같은 줄로 다시 걸림 [T] | 오류 뒤 `list`에는 사용자가 말한 필터만 붙이도록 SKILL.md 변경. 문서 문구만 검사 [S] | 첫 게시에서 remap 실패로 한 번 헛돎 [V] | 72분 리뷰에서 오탐 LIMIT_NOTICE와 라벨 병합 결함으로 결과 없는 런 하나가 메인 cache_read 4,504,158, 브라우저 cache_read 2,022,710 토큰을 씀 [L]. 두 결함은 수정되고 회귀 테스트가 있음 [T] |
| Cross-skill interaction | couch-prose의 `rules.json`을 공유 원본으로 읽고 규칙 문구 사본이 없음(생성 문서 제외) [T] | 같은 원본을 couch-report와 공유 [T] | 해당 없음: 다른 스킬과 자료 공유 없음(소스 import 대조) [S] | couch-comments 모듈 공유. 토큰 영향 없음 [S] | 브라우저 자식이 사용자 전역 CLAUDE.md를 계속 읽음(2,362 B) [V, 탐침] |

## 확인된 낭비

| 우선순위 | 스킬 | 위치(변경 전) | 재현 조건 | 원인 | 개선 | 위험 | 근거 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P1 | couch-toss | `couch-toss/src/chatgpt.rs:223-237` | 아무 전송 | 브라우저 자식이 사용자 설정 전체를 싣고 뜸 | `--strict-mcp-config`, `--settings {"outputStyle":"default","disableAllHooks":true}` 추가 | Chrome 도구가 빠지면 전송 불가. 탐침 2회와 실제 리뷰 4회 전송에서 9개 도구 유지 확인 | 실사용 로그, 같은 warm 상태 비교: 첫 요청 총입력 p50 19,891 → 13,602 토큰(격리 4세션, 미격리 22세션, 서로 다른 작업). 1차의 탐침 cache_creation -84.0%는 cold 대 warm 비교라 철회 |
| P1 | couch-report | `couch-report/SKILL.md:18-24`, `scripts/lib/pipeline.mjs:41-59` | 위반이 있는 보고서 수정 | fix가 lint 전체를 돌리는데 절차는 lint, fix, lint | 반복마다 `S fix` 한 번. fix 출력에 고친 포인터와 되돌린 수 한 줄 | 없음. fix의 수정 범위와 종료 코드는 그대로 | bench: 반복당 호출 3 → 1 |
| P2 | couch-report | `couch-report/scripts/lib/rules.mjs:257-270`, `scripts/lib/pipeline.mjs:96-102` | 위반 30~150건, 렌더 실패 | 줄마다 경로 반복, viewport·theme마다 같은 결함 반복 | 파일당 `file <경로>` 머리줄 한 번, 같은 렌더 결함은 한 줄로 묶음(텍스트 출력만) | `--json` 출력은 바이트 그대로 | bench: 렌더 텍스트 20 → 6줄 |
| P2 | couch-prose | `couch-prose/check.mjs:27-28, 52`, `SKILL.md:12-15` | 걸린 줄이 많은 글 | 걸린 줄마다 규칙 설명, 반복마다 본문 재전송 | 걸린 줄에는 걸린 표현만, 규칙 설명은 규칙마다 한 번. 초안은 파일에 쓰고 `P <file>`로 검사 | 규칙 원본·검출·종료 코드는 그대로 | bench: 40건 9,247 → 5,593 B |
| P2 | couch-handover | `couch-handover/src/main.rs:86-99`, `SKILL.md:34` | 세션이 많은 컴퓨터 | `list`에 상한 없음 | 텍스트는 기본 20개와 `... K more` 줄, `--limit`·`--all` 추가. JSON은 그대로 전부 | 21번째 이후 세션을 찾으려면 `--all` 필요 | bench: 200세션 10,200 → 1,056 B |
| P2 | couch-review | `couch-review/scripts/sync.mjs:53-71` | 바뀐 파일 112개, 첫 게시 | 경로 전체 출력, 첫 게시에 실패하는 remap 지시 | 경로 20개 + `(+K more)`, `db_query` 줄은 전부 유지. 상태가 없으면 바로 build로 안내 | 없음. remap·build 동작은 그대로 | bench: 첫 게시 호출 3 → 2 |
| P2 | couch-toss | `couch-toss/src/run.rs:1085-1097`, `SKILL.md:34`, `src/session.rs:308-314` | 모든 VERIFY_FINDINGS 턴 | 세션이 지적 내용을 보려고 원장을 따로 읽음. 실사용 9턴 모두 이 읽기가 그 요청의 유일한 도구 호출이라 순차 요청이 1회 늘어남 | VERIFY_FINDINGS에 `due`(다룰 지적의 행)를 넣음. v2는 항상 같은 `status`, null 칸, 세션이 이미 쓴 evidence를 뺌 | 원장의 일부만 grep하는 세션과 비교하면 바이트는 비슷함. evidence가 필요하면 원장을 열어야 함 | 전체 경로 bench(v2): VERIFY 턴마다 세션 호출 1회 감소, 세션 입출력 바이트는 grep base 대비 -9.2% ~ +1.2%. 실사용: 원장 읽기 9/9턴 → 0/2턴 |
| P3 | couch-review | `couch-review/SKILL.md:11, 22-24, 40` | 첫 claude-artifacts 호출 | 도구를 나눠 찾음 | ToolSearch `select:` 한 번으로 다섯 도구를 불러옴 | 없음 | 로그: 50세션 중 14세션에서 2회 이상 |

## 미검증 후보

실행으로 확인하지 못했거나 측정 근거가 부족해 고치지 않은 항목입니다. 위치는 변경 전 트리 기준입니다.

| 우선순위 | 스킬 | 위치(변경 전) | 재현 조건 | 원인 | 개선 | 위험 | 근거 |
| --- | --- | --- | --- | --- | --- | --- | --- |
| P3 | couch-toss | `couch-toss/agents/chatgpt-browser.md:19-86`, `couch-toss/src/chatgpt.rs:232` | 아무 전송 | 출력 스키마가 프롬프트 본문과 `--json-schema` 인자로 두 번 전달됨 | 프롬프트 쪽 스키마 블록 제거 | 자식이 `StructuredOutput` 형식을 틀리면 전송 결과를 못 쓸 수 있음. 실제 전송으로만 검증 가능해 바꾸지 않음 | 매트릭스 Prompt bloat: 프롬프트 7,324 B 중 스키마 1,509 B(바이트 측정, 토큰 미측정) |
| P3 | couch-toss | `couch-toss/src/chatgpt.rs:223-237` | 실제 브라우저 실행 한 번 | 요청마다 새 자식 프로세스가 떠서 요청당 줄어든 컨텍스트가 실행 전체에 걸쳐 쌓일 것으로 봄 | 해당 없음(추정 확인용 기록) | 서로 다른 작업의 세션을 비교해 실행당 절감률을 적으면 과대 주장이 됨 | 실사용 로그에서 같은 요청 순번의 총입력 p50이 #1 19,891 → 13,602, #10 36,352 → 26,777 토큰입니다(warm, 격리 4세션 대 미격리 22세션). 작업이 같지 않고 격리 cold 표본이 없어 실행당 절감률은 적지 않음 |
| P3 | couch-report, couch-prose | `couch-report/SKILL.md:3`, `couch-prose/SKILL.md:3` | "기존 문서 교정"처럼 두 스킬 설명에 모두 걸리는 요청 | 두 설명의 활성화 범위가 겹침 | 설명 문구를 나눠 적기 | 잘못 고치면 한쪽 스킬이 호출되지 않을 수 있음. 라우팅을 시험하지 못해 바꾸지 않음 | 두 `description` 원문 대조만 함. 실제 오라우팅 사례는 관측하지 못함 |
| P3 | couch-toss | `couch-toss/SKILL.md:35, 45` | 검사 여러 개, 지적 여러 개 | `check`와 `resolve`를 항목마다 한 번씩 호출 | 여러 항목을 한 번에 받는 호출로 묶기 | 항목별 증거·상태 기록 계약이 바뀔 수 있음 | 관측 기간에 실사용 호출이 없어 효과 미측정(소스 확인만) |
| P3 | couch-handover | `couch-handover/SKILL.md:30, 34`, `couch-handover/src/resolver.rs:986-1010` | 코드 뜻을 찾을 때, 후보가 많은 `AMBIGUOUS_SESSION` | 오류 코드 하나 때문에 `references/schema.md`(34,258 B)를 통째로 읽을 수 있고, 후보 목록 `ambiguous`에 상한이 없음 | 코드별 부분만 읽기, 후보 목록 상한 | 후보를 줄이면 사용자가 원하는 세션을 고르지 못할 수 있음 | 소스 확인과 파일 크기 측정만 함. 실제 읽기 사례는 로그에서 확인하지 못함 |

## 구현한 변경

| 스킬 | 변경 | 파일 |
| --- | --- | --- |
| couch-report | 반복마다 `S fix` 한 번, `fix: applied <N> edit(s): <포인터> reverted <M>` 줄, 파일 머리줄과 경로 없는 진단 줄, 같은 렌더 결함 묶기 | `couch-report/SKILL.md`, `couch-report/scripts/lib/pipeline.mjs`, `couch-report/scripts/lib/rules.mjs` |
| couch-prose | 걸린 줄은 걸린 표현만, 규칙 설명은 아래에 규칙마다 한 번. 파일 기반 검사 반복, `--rules`는 대화마다 한 번 | `couch-prose/check.mjs`, `couch-prose/SKILL.md` |
| couch-handover | `list` 기본 20개, `--limit <N>`, `--all`. 오류 뒤에는 사용자가 말한 필터만 붙여 목록을 보여 줌 | `couch-handover/src/cli.rs`, `couch-handover/src/main.rs`, `couch-handover/SKILL.md`, `couch-handover/README.md`, `couch-handover/references/schema.md` |
| couch-review | plan 경로 20개 상한, 첫 빌드 안내, ToolSearch 한 번 | `couch-review/scripts/sync.mjs`, `couch-review/SKILL.md` |
| couch-toss | 브라우저 자식 격리 플래그, VERIFY_FINDINGS `due`. 2차에서 `due` 행을 `DueFinding`(id, severity, path, line, issue, fix, reported_round, 이전 답이 있을 때만 work_status·work_round)으로 줄임. 이전 턴 헤더를 읽도록 `due`에 기본값을 둠 | `couch-toss/src/chatgpt.rs`, `couch-toss/src/ledger.rs`, `couch-toss/src/run.rs`, `couch-toss/src/session.rs`, `couch-toss/SKILL.md`, `couch-toss/references/protocol.md`, `couch-toss/tests/review_loop.rs`, `couch-toss/tests/continuation.rs` |
| 계측 | 로그 집계기, 오프라인 비교 벤치마크. 2차에서 couch-toss 전체 경로 시나리오(정상, 다중 라운드, 대규모, 반복, 실패, 재개), base 원장 읽기 방식 두 가지, 결과 동등성(`same`), 실행 시간(`--repeat` 중앙값)을 더하고, 브라우저 자식과 VERIFY_FINDINGS 턴 집계기와 매트릭스 재현 테스트를 추가 | `tools/token-audit/scan-logs.mjs`, `tools/token-audit/bench.mjs`, `tools/token-audit/scan-toss.mjs`, `tests/token-audit-bench.test.mjs`, `tests/token-audit-toss.test.mjs`, `tests/token-audit-matrix.test.mjs` |

모델, effort, 도구 목록, 검사 단계, 승인·반박·복구 계약, 요청 ID, 중복 전송 기록은 바꾸지 않았습니다.

## 채택하지 않은 후보

| 후보 | 이유 |
| --- | --- |
| 브라우저 자식에서 사용자 CLAUDE.md 빼기(`--setting-sources`에서 user 제외) | 사용자 설정의 env(HTTPS_PROXY, NO_PROXY, NODE_EXTRA_CA_CERTS)까지 빠져 프록시 환경에서 전송이 깨질 수 있습니다. 남은 비용(2,362 B)은 기록만 합니다. |
| 브라우저 자식 세션 재사용, 모델·effort 낮추기 | 요청 조건이 금지합니다. |
| couch-report doctor 출력 줄이기 | 관측 기간 호출 4회로 효과가 작습니다. |
| couch-report HTML audit의 exit 2 | 렌더 검사가 항상 INCOMPLETE라서 생기는 동작이고, 바꾸면 검사 강도가 바뀝니다. |
| couch-prose 문장당 규칙 하나만 잡는 동작, 남긴 예외 허용 표시 | 검출 결과가 바뀝니다. |
| couch-prose 자동 수정 | 위험 낮게 고칠 수 있는 규칙이 2개뿐입니다. |
| couch-toss `report.txt` 줄이기 | 사용자가 보는 결과가 바뀝니다. |
| couch-toss 브라우저 usage를 보고서에 싣기 | 현재 버려지는 값(`couch-toss/src/chatgpt.rs:357-413`)이지만 보고서 형식이 바뀝니다. 기록만 합니다. |
| couch-review build의 컴파일러 stderr 캡처 | 실제 로그에 큰 컴파일러 출력이 없었습니다. |
| couch-review db_query 필드 선택 | MCP 스키마에 필드 선택이 없습니다(slug, collection, where, orderBy, limit, cursor). |
| 브라우저 자식 cold 비교를 위한 추가 탐침 | 승인 범위(UD-002, 최대 3회)에 1회가 남았지만, 1회로는 같은 조건의 cold·warm 짝을 만들 수 없어 쓰지 않았습니다. |
| couch-toss 라운드마다 검사 다시 실행하지 않기 | 72분 중 약 26분을 차지하지만, 리뷰한 코드 상태를 증명하는 계약이라 바꾸지 않았습니다. |
| `due`를 TOON 표로 출력하거나 `findings` ID 목록 빼기 | 액션은 JSON 한 줄 계약이고 줄어드는 양이 지적당 수십 바이트라 바꾸지 않았습니다. |
| `due`에 evidence 남기기 | 같은 세션은 이미 자기 evidence를 컨텍스트에 갖고 있고, 후속 세션은 CONTINUATION의 미해결 지적에서 받습니다. 그 밖의 경우에는 원장을 엽니다. |
| couch-handover `references/schema.md` 부분 조회 안내 | 사용 세션에서 이 파일을 읽은 기록이 없어 근거가 없습니다. |

이미 절약하고 있는 부분도 확인했습니다. couch-toss는 2라운드부터 증분 패치(47,907 → 4,215 B)를 보내고, 리뷰 규칙은 SESSION_INIT에만 싣고, 이미 보낸 자료는 다시 보내지 않고, 진전 없는 반복과 중복 전송을 막습니다. 훅은 거부할 때 말고는 아무것도 출력하지 않습니다.

## 토큰 외 결함

사용자 결정(UD-004)에 따라 첫 게시 remap 실패만 고치고 아래는 기록만 합니다.

- couch-review `ack`가 화면에 찍히지 않은 81번째 이후 비밀값 후보까지 확인 처리합니다(`couch-review/scripts/sync.mjs:116-121`, `couch-review/scripts/build.mjs:246`).
- 게시가 실패해도 `last-build.json`이 이미 써져 다음 실행이 낡은 페이지를 그대로 건너뜁니다(`couch-review/scripts/build.mjs:213`).
- 버전 충돌로 다시 시도할 때 일부만 쓴 db_write 뒤의 remap이 줄 이동을 두 번 적용할 수 있습니다.
- couch-toss 설치 파일(`couch-toss/bin/couch-toss`)은 git이 무시하고 손으로 복사되므로 소스와 어긋날 수 있습니다. 72분 리뷰의 첫 두 전송이 이 때문에 격리 플래그 없이 실행됐습니다. 설치 절차는 이번 범위 밖이라 기록만 합니다.
- 72분 리뷰에서 드러난 LIMIT_NOTICE 오탐(`couch-toss/agents/chatgpt-browser.md`)과 라벨 병합 결함(`couch-toss/src/exchange.rs`)은 리뷰 도중 고쳤습니다. 라벨 병합에는 회귀 테스트가 있고, LIMIT_NOTICE 조건은 에이전트 지시문이라 실제 화면에서만 확인할 수 있습니다.

## 한계

- 1차·2차 변경 뒤의 Claude 토큰을 같은 작업으로 비교한 측정은 없습니다. 변경 후 수치는 CLI 입출력의 바이트·줄·호출 수, 탐침 2회, 그리고 서로 다른 작업의 실사용 로그뿐입니다. 그래서 토큰 절감률은 어디에도 적지 않았습니다.
- 격리 플래그를 켠 브라우저 자식의 실제 전송·수집은 1차 변경 리뷰에서 4회 성공했습니다(DONE, Chrome 도구 유지). 격리한 cold 표본은 없어 cold 끼리의 비교는 하지 못했습니다.
- v2 `due`는 실제 ChatGPT 리뷰로 돌려 보지 않았습니다. 스킬이 실행하는 `couch-toss/bin/couch-toss`가 아직 이전 빌드라 사용자가 다시 설치해야 실제 실행에 반영됩니다.
- resume 시나리오는 rotation을 실제로 일으키지 않고, 각 바이너리가 출력한 VERIFY_FINDINGS 액션에서 계산했습니다. 후속 프롬프트가 액션을 그대로 싣는 것은 소스와 `couch-toss/tests/continuation.rs`로 확인했습니다. CONTINUATION 문서 크기는 세 트리가 같아 비교에서 뺐습니다.
- 후속 세션 프롬프트에서 `due`를 빼는 변경은 시도했다가 되돌렸습니다. 교체 시점 뒤에 리뷰 답이 들어오면 CONTINUATION의 지적 행이 낡을 수 있고, 그 경우를 rotation 테스트로 증명하지 못했기 때문입니다.
- VERIFY_FINDINGS 턴의 실사용 비교는 `due` 이전 9턴(세션 4개)과 이후 2턴(세션 1개)뿐이고 작업이 다릅니다.
- 출력 스타일, 라우팅, 지적 판단 품질처럼 LLM 판단에 기대는 항목은 결정론적으로 재현할 수 없어 [S]나 [L]로 남겼습니다.
- `o200k_base` 측정값(couch-handover `examples/measure.rs`, `references/performance.md`)은 내보낸 문서의 크기이고 스킬 실행 비용이 아닙니다. 여기서는 쓰지 않았습니다.
