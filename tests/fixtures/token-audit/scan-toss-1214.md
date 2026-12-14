## Browser agent sessions (settings, cache state of the first request)
| group | sessions | requests p50 | first total p50 | first cache_creation p50 | first cache_read p50 | total at #1 p50 | total at #2 p50 | total at #3 p50 | total at #5 p50 | total at #10 p50 | mcp instruction bytes p50 |
|---|---|---|---|---|---|---|---|---|---|---|---|
| isolated warm | 4 | 27 | 13602 | 6089 | 7511 | 13602 | 19612 | 20267 | 22358 | 26777 | 1135 |
| user cold | 3 | 23 | 22623 | 22621 | 0 | 22623 | 28655 | 29092 | 31364 | 35260 | 10129 |
| user warm | 22 | 28 | 19891 | 13645 | 7472 | 19891 | 27673 | 28659 | 30874 | 36352 | 6824 |

## VERIFY_FINDINGS turns of the main session
| action | turns | from a prompt | with a ledger read | ledger reads | reads alone in their request | ledger bytes p50 | action bytes p50 | requests p50 | cache_read per request p50 |
|---|---|---|---|---|---|---|---|---|---|
| due | 2 | 0 | 0 | 0 | 0 | - | 2579 | 6 | 153284 |
| no due | 9 | 8 | 9 | 9 | 9 | 3350 | 297 | 8 | 135362 |
