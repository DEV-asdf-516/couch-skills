import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { scanToss } from '../tools/token-audit/scan-toss.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
const script = join(root, 'tools/token-audit/scan-toss.mjs');
const time = (minute) => new Date(Date.UTC(2026, 0, 5, 9, minute)).toISOString();
let counter = 0;
const uuid = () => `u-${++counter}`;

function assistant(minute, request, usage, tools = []) {
  return { type: 'assistant', uuid: uuid(), timestamp: time(minute), requestId: request, message: { id: `m-${request}`, role: 'assistant', usage, content: tools.map(([id, command]) => ({ type: 'tool_use', id, name: 'Bash', input: { command } })) } };
}
const usage = (creation, read, input = 2, output = 50) => ({ input_tokens: input, output_tokens: output, cache_creation_input_tokens: creation, cache_read_input_tokens: read });
const result = (minute, id, text) => ({ type: 'user', uuid: uuid(), timestamp: time(minute), message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content: text }] } });
const prompt = (minute, text) => ({ type: 'user', uuid: uuid(), timestamp: time(minute), message: { role: 'user', content: text } });
const attachment = (minute, type, size = 10) => ({ type: 'attachment', uuid: uuid(), timestamp: time(minute), attachment: { type, content: 'x'.repeat(size) } });

function write(dir, project, name, entries) {
  mkdirSync(join(dir, project), { recursive: true });
  writeFileSync(join(dir, project, `${name}.jsonl`), entries.map((entry) => JSON.stringify(entry)).join('\n') + '\n');
}

const LEDGER = '/work/.git/couch-toss/workflows/w/runs/r/findings.toon';
const ACTION = `{"action":"VERIFY_FINDINGS","run":"r","round":1,"findings":["R01","R02"],"ledger":"${LEDGER}"}`;
const DUE_ACTION = `{"action":"VERIFY_FINDINGS","run":"r","round":1,"findings":["R01"],"ledger":"${LEDGER}","due":[{"id":"R01"}]}`;

function fixture() {
  const dir = mkdtempSync(join(tmpdir(), 'scan-toss-'));
  const agents = '-work--git-couch-toss-workflows-w-runs-r-rounds-1';
  write(dir, agents, 'a-user-cold', [attachment(0, 'output_style_instructions'), attachment(0, 'mcp_instructions_delta', 9000), assistant(0, 'q1', usage(22000, 0)), assistant(1, 'q2', usage(5000, 22000))]);
  write(dir, agents, 'a-user-warm', [attachment(2, 'hook_success'), assistant(2, 'q3', usage(15000, 7000)), assistant(3, 'q3', usage(15000, 7000)), assistant(3, 'q4', usage(4000, 22000))]);
  write(dir, agents, 'a-isolated-warm', [attachment(4, 'mcp_instructions_delta', 900), assistant(4, 'q5', usage(6000, 7500)), assistant(5, 'q6', usage(3000, 13500))]);
  write(dir, '-work', 'main', [
    prompt(10, 'please review'),
    assistant(10, 'm1', usage(100, 50000), [['t1', 'cat /tmp/task.output']]),
    result(10, 't1', ACTION),
    assistant(11, 'm2', usage(100, 60000), [['t2', `grep -E "^  R(01|02)," '${LEDGER}'`]]),
    result(11, 't2', '  R01,P2,a,1,b,c\n  R02,P2,a,1,b,c\n'),
    assistant(12, 'm3', usage(100, 61000), [['t3', 'sed -n 1,9p code.txt'], ['t4', `cat '${LEDGER}'`]]),
    result(12, 't3', 'code'),
    result(12, 't4', 'ledger'),
    assistant(13, 'm4', usage(100, 62000), [['t5', 'couch-toss resolve R01 FIXED --run r --evidence "rows in findings.toon were stale"']]),
    result(13, 't5', ''),
    assistant(14, 'm5', usage(100, 63000), [['t6', 'couch-toss run chatgpt']]),
    result(14, 't6', DUE_ACTION),
    assistant(15, 'm6', usage(100, 64000), [['t7', 'couch-toss resolve R01 FIXED --run r --evidence y']]),
    result(15, 't7', ''),
    prompt(16, `Action: ${ACTION}\nJudge the findings.`),
    assistant(16, 'm7', usage(100, 70000), [['t8', `cat '${LEDGER}'`]]),
    result(16, 't8', 'ledger rows'),
    prompt(17, 'thanks'),
    assistant(17, 'm8', usage(100, 80000)),
  ]);
  return dir;
}

test('browser sessions are grouped by settings and the cache state of their first request', () => {
  const report = scanToss({ root: fixture() });
  const groups = Object.fromEntries(report.agents.map((row) => [row.key, row]));
  assert.deepEqual(Object.keys(groups), ['isolated warm', 'user cold', 'user warm']);
  assert.equal(groups['user cold'].firstTotalP50, 22002);
  assert.equal(groups['user cold'].firstReadP50, 0);
  assert.equal(groups['user warm'].firstTotalP50, 22002);
  assert.equal(groups['user warm'].requestsP50, 2);
  assert.equal(groups['isolated warm'].firstCreationP50, 6000);
  assert.equal(groups['isolated warm'].totalAtIndexP50[2], 16502);
  assert.equal(groups['isolated warm'].totalAtIndexP50[3], null);
});

test('VERIFY_FINDINGS turns count ledger reads, reads alone in their request and the requests of the turn', () => {
  const report = scanToss({ root: fixture() });
  const groups = Object.fromEntries(report.cycles.map((row) => [row.key, row]));
  assert.equal(groups['no due'].n, 2);
  assert.equal(groups['no due'].fromPrompt, 1);
  assert.equal(groups['no due'].withLedgerRead, 2);
  assert.equal(groups['no due'].ledgerReads, 3);
  assert.equal(groups['no due'].ledgerReadsAlone, 2);
  assert.equal(groups['no due'].requestsP50, 1);
  assert.equal(groups.due.n, 1);
  assert.equal(groups.due.withLedgerRead, 0);
  assert.equal(groups.due.requestsP50, 1);
});

test('the window drops records outside --since and --until', () => {
  const report = scanToss({ root: fixture(), since: time(14), until: time(16) });
  assert.deepEqual(report.agents, []);
  assert.deepEqual(report.cycles.map((row) => [row.key, row.n]), [['due', 1]]);
  const agents = scanToss({ root: fixture(), since: time(4), until: time(5) }).agents;
  assert.deepEqual(agents.map((row) => [row.key, row.n, row.requestsP50, row.firstTotalP50]), [['isolated warm', 1, 1, 13502]]);
});

test('the command prints only numbers and group names, and bad options exit 2', () => {
  const dir = fixture();
  const run = spawnSync(process.execPath, [script, '--root', dir], { encoding: 'utf8' });
  assert.equal(run.status, 0, run.stderr);
  assert.match(run.stdout, /^## Browser agent sessions/);
  assert.ok(!run.stdout.includes(dir) && !run.stdout.includes('findings.toon') && !run.stdout.includes('a-user-cold'));
  for (const args of [['--bogus'], ['--since', 'not-a-date'], ['--root']]) {
    const bad = spawnSync(process.execPath, [script, ...args], { encoding: 'utf8' });
    assert.equal(bad.status, 2);
    assert.match(bad.stderr, /^usage: /);
  }
});
