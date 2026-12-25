import assert from 'node:assert/strict';
import { readFileSync, statSync } from 'node:fs';
import { join } from 'node:path';
import { spawnSync } from 'node:child_process';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { formatResult } from '../couch-report/scripts/lib/diagnostics.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
const read = (path) => readFileSync(join(root, path), 'utf8');

const SECTIONS = {
  'docs/token-audit.md': ['조사 기준', '실행 경로', '실사용 기준선', '구간 결과와 소요 시간', 'couch-toss 실제 리뷰 재검증', '감사 매트릭스', '확인된 낭비', '미검증 후보', '구현한 변경', '채택하지 않은 후보', '토큰 외 결함', '한계'],
  'docs/token-benchmark.md': ['측정 환경', '결과', '브라우저 에이전트 캐시 비교', '다시 실행하는 방법', '측정하지 않은 지표', '남은 개선 후보'],
  'docs/token-acceptance.md': ['판정 요약', ...Array.from({ length: 8 }, (_, i) => `기준 ${i + 1}. ${['감사 범위', '실사용 기준선', '후보 검증', '개선 구현과 전후 입증', '회귀 없음', '전체 테스트', '문서 일치와 재실행', '구분 보고'][i]}`), '검증 환경'],
};
const PRIVATE = [
  ['absolute home path', /\/Users\/|\/home\/[a-z]/],
  ['UUID-shaped id', /[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}/i],
  ['email address', /[\w.+-]+@[\w-]+\.[a-z]{2,}/i],
];

for (const [path, sections] of Object.entries(SECTIONS)) {
  test(`${path} has its sections and no private data`, () => {
    const text = read(path);
    const headings = [...text.matchAll(/^## (.+)$/gm)].map((match) => match[1]);
    assert.deepEqual(headings, sections);
    for (const [name, pattern] of PRIVATE) assert.doesNotMatch(text, pattern, name);
  });
}

test('the audit matrix has 12 areas for the five skills and every N/A has a reason', () => {
  const text = read('docs/token-audit.md');
  const matrix = text.slice(text.indexOf('## 감사 매트릭스'), text.indexOf('## 확인된 낭비'));
  const rows = matrix.split('\n').filter((line) => line.startsWith('| ') && !line.startsWith('| 영역') && !line.startsWith('| ---'));
  assert.equal(rows.length, 12);
  for (const row of rows) {
    const cells = row.split(' | ').slice(1);
    assert.equal(cells.length, 5, row);
    for (const cell of cells.filter((value) => value.startsWith('해당 없음'))) assert.match(cell, /^해당 없음: \S/, row);
  }
});

const SINCE = 'tests/fixtures/token-audit/scan-since-1201.md';
const ALL = 'tests/fixtures/token-audit/scan-all.md';
const UNTIL = '2026-12-14T06:00:00Z';
const fixtureText = (report) => `${report.slice(0, report.indexOf('## Models and tool calls')).trimEnd()}\n`;
const DOC_SKILLS = { 'couch-toss 메인 세션': 'couch-toss', 'couch-toss 브라우저 에이전트': 'couch-toss', '둘 이상의 스킬이 켜진 턴': 'shared', '스킬이 켜지지 않은 구간': 'unattributed' };

const section = (text, heading) => {
  const start = text.indexOf(`## ${heading}\n`);
  const end = text.indexOf('\n## ', start + 1);
  return text.slice(start, end === -1 ? text.length : end);
};
const tableRows = (text) => text.split('\n').filter((line) => line.startsWith('| ') && !line.startsWith('| ---') && !line.startsWith('|---')).map((line) => line.split('|').slice(1, -1).map((cell) => cell.trim()));
const scanRows = (text, heading) => new Map(tableRows(section(text, heading)).slice(1).map((cells) => [`${cells[0]} ${cells[1]}`, cells]));
const grouped = (value) => Number(value).toLocaleString('en-US');
const mentions = (text, value) => new RegExp(`(?<![\\d,.])${grouped(value)}(?!,?\\d)`).test(text);

test('the real-log numbers in the audit are copied from the analyzer output', () => {
  const doc = read('docs/token-audit.md');
  const since = read(SINCE);
  const all = read(ALL);
  const sums = scanRows(since, 'Segments and token sums');
  const stats = scanRows(since, 'Per-segment statistics (mean / p50 / p95)');
  const baseline = section(doc, '실사용 기준선');
  const rows = tableRows(baseline).slice(1);
  assert.equal(rows.length, 8);
  for (const [label, bucket, ...cells] of rows) {
    const key = `${DOC_SKILLS[label] ?? label} ${bucket}`;
    const sum = sums.get(key);
    const stat = stats.get(key);
    assert.ok(sum && stat, key);
    const p50 = (cell) => cell.split(' / ')[1];
    const expected = [sum[2], sum[4], sum[6], sum[7], sum[8], p50(stat[6]), p50(stat[7])];
    cells.forEach((cell, index) => {
      if (cell !== '-') assert.equal(cell.replaceAll(',', ''), expected[index], `${key} column ${index + 3}`);
    });
  }

  const review = scanRows(all, 'Segments and token sums').get('couch-review use');
  for (const value of [review[2], review[4], review[6], review[8]]) assert.ok(mentions(baseline, value), `full-history couch-review use ${value}`);

  const basis = section(doc, '조사 기준');
  for (const report of [since, all]) {
    const counts = /files (\d+), sessions (\d+), malformed lines (\d+), duplicate entries (\d+), merged request lines (\d+)/.exec(report);
    assert.ok(counts);
    for (const value of counts.slice(1)) assert.ok(mentions(basis, value), `sample count ${value}`);
  }
});

test('the analyzer fixtures match a scan of the local session logs', { skip: process.env.COUCH_TOKEN_AUDIT_REAL_LOGS !== '1' && 'set COUCH_TOKEN_AUDIT_REAL_LOGS=1 to rescan the local logs' }, () => {
  const scan = (args) => {
    const run = spawnSync(process.execPath, [join(root, 'tools/token-audit/scan-logs.mjs'), ...args, '--until', UNTIL], { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
    assert.equal(run.status, 0, run.stderr);
    return fixtureText(run.stdout);
  };
  assert.equal(scan(['--since', '2026-12-01']), read(SINCE));
  assert.equal(scan([]), read(ALL));
});

test('skill texts describe the changed outputs and steps', () => {
  const report = read('couch-report/SKILL.md');
  assert.match(report, /^4\. `S fix /m);
  assert.match(report, /fix: applied <N> edit\(s\)/);
  assert.match(report, /`file <파일>`/);
  assert.ok(statSync(join(root, 'couch-report/SKILL.md')).size <= statSync(join(root, 'couch-review/SKILL.md')).size);
  const fix = formatResult({ command: 'fix', status: 'ok', diagnostics: [], applied: ['/title'], reverted: [], directives: 0 });
  assert.match(fix, /^fix: applied 1 edit\(s\): \/title reverted 0$/m);

  const prose = read('couch-prose/SKILL.md');
  assert.match(prose, /`P <file>`/);
  assert.match(prose, /대화마다 한 번/);

  const review = read('couch-review/SKILL.md');
  assert.match(review, /`no last-build\.json: first build`/);
  assert.match(review, /`ToolSearch` 를 한 번만/);
  assert.match(read('couch-review/scripts/sync.mjs'), /no last-build\.json: first build, run build \(no remap\)/);

  for (const path of ['couch-handover/SKILL.md', 'couch-handover/README.md', 'couch-handover/references/schema.md', 'README.md']) {
    const text = read(path);
    assert.match(text, /--limit/, path);
    assert.match(text, /--all/, path);
  }
  assert.match(read('couch-handover/references/schema.md'), /\.\.\. K more \(--limit <N> or --all\)/);

  assert.match(read('couch-toss/SKILL.md'), /`due`/);
  assert.match(read('couch-toss/references/protocol.md'), /`due`/);

  const readme = read('README.md');
  assert.match(readme, /docs\/token-audit\.md/);
  assert.match(readme, /docs\/token-benchmark\.md/);
  assert.match(readme, /docs\/token-acceptance\.md/);
  assert.match(readme, /scan-toss\.mjs/);
});

const OUTCOMES = 'tests/fixtures/token-audit/scan-outcomes-1201.md';
const TOSS = 'tests/fixtures/token-audit/scan-toss-1214.md';
const TOSS_UNTIL = '2026-12-14T12:00:00Z';
const fixtureRows = (text, heading) => tableRows(section(text, heading)).slice(1);

test('the segment outcome table in the audit is copied from the analyzer output', () => {
  const rows = new Map(fixtureRows(read(OUTCOMES), 'Segment outcomes and duration').map((cells) => [`${cells[0]} ${cells[1]}`, cells]));
  const doc = tableRows(section(read('docs/token-audit.md'), '구간 결과와 소요 시간')).slice(1);
  assert.equal(doc.length, 6);
  for (const [label, bucket, ...cells] of doc) {
    const key = `${DOC_SKILLS[label] ?? label} ${bucket}`;
    assert.deepEqual(cells, rows.get(key)?.slice(2), key);
  }
});

test('the couch-toss real-log tables in the benchmark are copied from scan-toss', () => {
  const fixture = read(TOSS);
  const agents = new Map(fixtureRows(fixture, 'Browser agent sessions (settings, cache state of the first request)').map((cells) => [cells[0], cells]));
  const cycles = new Map(fixtureRows(fixture, 'VERIFY_FINDINGS turns of the main session').map((cells) => [cells[0], cells]));
  const doc = read('docs/token-benchmark.md');
  const labels = { '미격리, cold': 'user cold', '미격리, warm': 'user warm', '격리, warm': 'isolated warm' };
  const agentRows = tableRows(doc.slice(doc.indexOf('### 실사용 브라우저 자식'), doc.indexOf('## 다시 실행하는 방법'))).slice(1);
  for (const [label, ...cells] of agentRows) {
    if (!labels[label]) {
      assert.equal(label, '격리, cold');
      assert.equal(agents.has('isolated cold'), false);
      continue;
    }
    const row = agents.get(labels[label]);
    assert.deepEqual(cells.map((cell) => cell.replaceAll(',', '')), [row[1], row[2], row[3], row[4], row[5], row[7], row[9], row[10], row[11]], label);
  }
  const cycleRows = tableRows(doc.slice(doc.indexOf('### couch-toss 실사용 VERIFY_FINDINGS 턴'), doc.indexOf('## 브라우저 에이전트 캐시 비교'))).slice(1);
  const keys = { '`due` 없음(base)': 'no due', '`due` 있음(v1)': 'due' };
  assert.equal(cycleRows.length, 2);
  for (const [label, turns, withRead, alone, ledger, action, requests, perRequest] of cycleRows) {
    const row = cycles.get(keys[label]);
    assert.equal(turns, row[1], label);
    assert.equal(withRead, row[3], label);
    if (alone !== '-') assert.equal(alone, `${row[5]} / ${row[4]}`, label);
    for (const [cell, value] of [[ledger, row[6]], [action, row[7]], [requests, row[8]], [perRequest, row[9]]]) assert.equal(cell.replaceAll(',', ''), value, label);
  }
});

test('the new analyzer fixtures match a scan of the local session logs', { skip: process.env.COUCH_TOKEN_AUDIT_REAL_LOGS !== '1' && 'set COUCH_TOKEN_AUDIT_REAL_LOGS=1 to rescan the local logs' }, () => {
  const run = (path, args) => {
    const result = spawnSync(process.execPath, [join(root, path), ...args], { encoding: 'utf8', maxBuffer: 64 * 1024 * 1024 });
    assert.equal(result.status, 0, result.stderr);
    return result.stdout;
  };
  const logs = run('tools/token-audit/scan-logs.mjs', ['--since', '2026-12-01', '--until', UNTIL]);
  assert.equal(logs.slice(logs.indexOf('## Segment outcomes and duration')), read(OUTCOMES));
  assert.equal(run('tools/token-audit/scan-toss.mjs', ['--until', TOSS_UNTIL]), read(TOSS));
});

test('the acceptance record judges each of the eight criteria with evidence and a reproduction', () => {
  const text = read('docs/token-acceptance.md');
  const summary = tableRows(section(text, '판정 요약')).slice(1);
  assert.deepEqual(summary.map((row) => row[0]), ['1', '2', '3', '4', '5', '6', '7', '8']);
  for (const [number, , verdict] of summary) {
    assert.match(verdict, /^(PASS|PARTIAL|FAIL)$/);
    const body = text.slice(text.indexOf(`## 기준 ${number}.`), text.indexOf('\n## ', text.indexOf(`## 기준 ${number}.`) + 1));
    assert.match(body, new RegExp(`^판정: ${verdict}$`, 'm'), number);
    assert.match(body, /^증거:|^HEAD\(/m, number);
    assert.match(body, /재현|명령/, number);
    if (verdict !== 'PASS') assert.match(body, /^미충족 사유:/m, number);
  }
  assert.doesNotMatch(text, /CLEAN_[A-Z_]+/);
});
