import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { cliCalls, scanLogs } from '../tools/token-audit/scan-logs.mjs';

const script = fileURLToPath(new URL('../tools/token-audit/scan-logs.mjs', import.meta.url));
const MARKER = 'MARKER-PROMPT-7f3a1c';
const USE_SESSION = 'sess-use-5b2e9d41';
const DEV_SESSION = 'sess-dev-8c4f0a77';
const AGENT_SESSION = 'sess-agent-1d6b3e52';
const USE_PROJECT = '-fixture-home-alpha-app';
const DEV_PROJECT = '-fixture-home-alpha-couch-skills';
const AGENT_PROJECT = '-fixture-home-alpha-couch-toss-workflows-r1';
const USE_CWD = '/fixture-home/alpha/app';
const DEV_CWD = '/fixture-home/alpha/couch-skills';
const AGENT_CWD = '/fixture-home/alpha/couch-toss-workflows/r1';

let clock = Date.parse('2026-11-01T10:00:00.000Z');
let counter = 0;

function base(session, cwd) {
  clock += 1000;
  counter += 1;
  return { uuid: `u-${counter}`, sessionId: session, cwd, version: '2.1.300', timestamp: new Date(clock).toISOString() };
}

function prompt(session, cwd, text) {
  return { ...base(session, cwd), type: 'user', origin: { kind: 'human' }, message: { role: 'user', content: text } };
}

function assistant(session, cwd, requestId, usage, content) {
  return { ...base(session, cwd), type: 'assistant', requestId, message: { id: `m-${requestId}`, role: 'assistant', model: 'claude-test-model', usage, content } };
}

function result(session, cwd, id, text, isError = false) {
  return { ...base(session, cwd), type: 'user', message: { role: 'user', content: [{ type: 'tool_result', tool_use_id: id, content: text, is_error: isError }] } };
}

const usage = (input, output) => ({ input_tokens: input, output_tokens: output, cache_creation_input_tokens: 10, cache_read_input_tokens: 100 });
const toolUse = (id, name, input) => ({ type: 'tool_use', id, name, input });
const jsonl = (entries) => `${entries.map((entry) => JSON.stringify(entry)).join('\n')}\n`;

function buildTree() {
  const root = mkdtempSync(join(tmpdir(), 'scan-fixture-'));
  const s = USE_SESSION;
  const c = USE_CWD;
  const shared = [
    prompt(s, c, `${MARKER} write the report and check prose`),
    assistant(s, c, 'req-a', usage(5, 1), [{ type: 'thinking', thinking: MARKER }]),
    assistant(s, c, 'req-a', usage(5, 3), [{ type: 'tool_use', id: 't-a', name: 'Skill', input: { skill: 'couch-report' } }]),
    result(s, c, 't-a', `${MARKER} loaded`),
    assistant(s, c, 'req-b', usage(7, 2), [toolUse('t-b', 'Skill', { skill: 'couch-skills:couch-prose' })]),
    result(s, c, 't-b', 'loaded'),
    assistant(s, c, 'req-c', usage(11, 4), [{ type: 'text', text: MARKER }]),
  ];
  const slashTime = clock + 1000;
  const slash = [
    prompt(s, c, '<command-message>couch-report</command-message>\n<command-name>/couch-report</command-name>'),
    assistant(s, c, 'req-d', usage(20, 1), [{ type: 'thinking', thinking: 'x' }]),
    assistant(s, c, 'req-d', usage(20, 1), [{ type: 'text', text: MARKER }]),
    assistant(s, c, 'req-d', usage(20, 6), [toolUse('t-d', 'Bash', { command: `cd ${USE_CWD} && node /fixture-home/alpha/couch-report/scripts/cli.mjs lint ${USE_CWD}/report.json` })]),
    result(s, c, 't-d', 'x'.repeat(100), true),
    assistant(s, c, 'req-e', usage(30, 2), [toolUse('t-e', 'Read', { file_path: `${USE_CWD}/a.txt` })]),
    result(s, c, 't-e', 'y'.repeat(40)),
  ];
  const duplicate = { ...slash[1] };
  const useLines = [...shared, ...slash, duplicate];
  const agentTime = slashTime + 2500;
  const subagent = [
    { uuid: 'u-sub-1', sessionId: s, cwd: c, isSidechain: true, agentId: 'a1', type: 'user', timestamp: new Date(agentTime).toISOString(), message: { role: 'user', content: MARKER } },
    { ...assistant(s, c, 'req-f', usage(40, 8), [toolUse('t-f', 'Grep', { pattern: MARKER })]), timestamp: new Date(agentTime + 500).toISOString(), isSidechain: true },
  ];
  const dev = [
    prompt(DEV_SESSION, DEV_CWD, '<command-name>/couch-review</command-name>'),
    assistant(DEV_SESSION, DEV_CWD, 'req-g', usage(50, 5), [{ type: 'text', text: 'ok' }]),
  ];
  const agent = [
    prompt(AGENT_SESSION, AGENT_CWD, `${MARKER} open chatgpt`),
    assistant(AGENT_SESSION, AGENT_CWD, 'req-h', usage(60, 6), [{ type: 'text', text: 'ok' }]),
  ];
  for (const [project, session, lines] of [[USE_PROJECT, USE_SESSION, useLines], [DEV_PROJECT, DEV_SESSION, dev], [AGENT_PROJECT, AGENT_SESSION, agent]]) {
    mkdirSync(join(root, project), { recursive: true });
    writeFileSync(join(root, project, `${session}.jsonl`), jsonl(lines));
  }
  mkdirSync(join(root, USE_PROJECT, USE_SESSION, 'subagents'), { recursive: true });
  writeFileSync(join(root, USE_PROJECT, USE_SESSION, 'subagents', 'agent-a1.jsonl'), jsonl(subagent));
  return root;
}

function row(report, skill, bucket) {
  return report.rows.find((candidate) => candidate.skill === skill && candidate.bucket === bucket);
}

test('requests are counted once and attributed to skill, shared and bucket rows', (t) => {
  const root = buildTree();
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const report = scanLogs({ root });

  const total = report.rows.reduce((sum, current) => sum + current.requests.sum + current.preActivation.requests, 0);
  assert.equal(total, 8);
  assert.equal(report.duplicateEntries, 1);

  const shared = row(report, 'shared', 'use');
  assert.equal(shared.segments.total, 1);
  assert.deepEqual(shared.segments.byActivation, { skill: 1 });
  assert.equal(shared.preActivation.requests, 1);
  assert.equal(shared.preActivation.output_tokens, 3);
  assert.equal(shared.requests.sum, 2);
  assert.equal(shared.tokens.input_tokens.sum, 18);
  assert.deepEqual(shared.toolCalls, { Skill: 2 });
  assert.equal(shared.toolResultBytes.sum, Buffer.byteLength(`${MARKER} loaded`) + Buffer.byteLength('loaded'));
  assert.equal(row(report, 'couch-prose', 'use'), undefined);

  const reportRow = row(report, 'couch-report', 'use');
  assert.deepEqual(reportRow.segments.byActivation, { slash: 1 });
  assert.equal(reportRow.requests.sum, 3);
  assert.equal(reportRow.tokens.input_tokens.sum, 90);
  assert.equal(reportRow.tokens.output_tokens.sum, 16);
  assert.equal(reportRow.tokens.cache_read_input_tokens.sum, 300);
  assert.deepEqual(reportRow.toolCalls, { Bash: 1, Read: 1, Grep: 1 });
  assert.equal(reportRow.toolResultBytes.sum, 140);
  assert.deepEqual(reportRow.cli, { 'couch-report lint': { calls: 1, errors: 1, outputBytes: { p50: 100, p95: 100 } } });
  assert.deepEqual(reportRow.models, { 'claude-test-model': 3 });

  assert.equal(row(report, 'couch-review', 'dev').requests.sum, 1);
  assert.equal(row(report, 'couch-review', 'use'), undefined);
  const agent = row(report, 'unattributed', 'agent');
  assert.equal(agent.requests.sum, 1);
  assert.equal(agent.tokens.input_tokens.sum, 60);
  assert.deepEqual(new Set(report.rows.map((current) => current.bucket)), new Set(['use', 'dev', 'agent']));
});

test('text and JSON output hold no prompt text, paths or session ids', (t) => {
  const root = buildTree();
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const forbidden = [MARKER, root, USE_SESSION, DEV_SESSION, AGENT_SESSION, USE_PROJECT, DEV_PROJECT, AGENT_PROJECT, USE_CWD, DEV_CWD, AGENT_CWD, 'agent-a1', 'fixture-home'];
  for (const args of [[], ['--json']]) {
    const run = spawnSync(process.execPath, [script, '--root', root, ...args], { encoding: 'utf8', env: { PATH: process.env.PATH, HOME: root } });
    assert.equal(run.status, 0, run.stderr);
    assert.match(run.stdout, /shared/);
    for (const text of forbidden) {
      assert.ok(!run.stdout.includes(text), `stdout leaks ${text}`);
      assert.ok(!run.stderr.includes(text), `stderr leaks ${text}`);
    }
  }
});

test('bad options exit 2 with one usage line', () => {
  for (const args of [['--since', 'not-a-date'], ['--repo-pattern', '('], ['--bogus', 'x'], ['--root']]) {
    const run = spawnSync(process.execPath, [script, ...args], { encoding: 'utf8' });
    assert.equal(run.status, 2);
    assert.match(run.stderr, /^usage: [^\n]*\n$/);
  }
});

function writeSession(root, project, session, lines, subagentLines) {
  mkdirSync(join(root, project), { recursive: true });
  writeFileSync(join(root, project, `${session}.jsonl`), jsonl(lines));
  if (!subagentLines) return;
  mkdirSync(join(root, project, session, 'subagents'), { recursive: true });
  writeFileSync(join(root, project, session, 'subagents', 'agent-b1.jsonl'), jsonl(subagentLines));
}

test('every CLI invocation of one Bash command counts and every invoked skill activates the turn', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'scan-multi-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const s = 'sess-multi-2a9c';
  const command = `node /x/couch-report/scripts/cli.mjs lint r.json && node /x/couch-prose/check.mjs --rules && node /x/couch-report/scripts/cli.mjs fix r.json`;
  writeSession(root, USE_PROJECT, s, [
    prompt(s, USE_CWD, 'start'),
    assistant(s, USE_CWD, 'req-m1', usage(5, 1), [toolUse('t-m', 'Bash', { command })]),
    result(s, USE_CWD, 't-m', 'z'.repeat(10), true),
    assistant(s, USE_CWD, 'req-m2', usage(6, 1), [toolUse('t-one', 'Bash', { command: 'node /x/couch-prose/check.mjs draft.md' })]),
    result(s, USE_CWD, 't-one', 'y'.repeat(7), true),
    assistant(s, USE_CWD, 'req-m3', usage(6, 1), [{ type: 'text', text: 'done' }]),
  ]);
  const report = scanLogs({ root });
  const sharedRow = row(report, 'shared', 'use');
  assert.equal(sharedRow.requests.sum, 2);
  assert.deepEqual(sharedRow.segments.byActivation, { cli: 1 });
  assert.deepEqual(sharedRow.cli, {
    'couch-prose check': { calls: 1, errors: 1, outputBytes: { p50: 7, p95: 7 } },
    'couch-prose rules': { calls: 1, errors: 0, outputBytes: { p50: 0, p95: 0 } },
    'couch-report fix': { calls: 1, errors: 0, outputBytes: { p50: 0, p95: 0 } },
    'couch-report lint': { calls: 1, errors: 0, outputBytes: { p50: 0, p95: 0 } },
    'multi-call': { calls: 1, errors: 1, outputBytes: { p50: 10, p95: 10 } },
  });
});

test('bare couch-handover and report flags before the subcommand are counted under their logical subcommand', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'scan-names-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const sessions = [
    ['sess-names-4e1d', ['couch-handover', 'cat couch-handover/SKILL.md && cd couch-handover']],
    ['sess-names-9b3f', ['node /x/couch-report/scripts/cli.mjs explain RULE-1', 'node /x/couch-report/scripts/cli.mjs --json lint r.json']],
  ];
  for (const [s, calls] of sessions) {
    writeSession(root, USE_PROJECT, s, [
      prompt(s, USE_CWD, 'start'),
      ...calls.flatMap((command, index) => [
        assistant(s, USE_CWD, `req-${s}-${index}`, usage(5, 1), [toolUse(`t-${s}-${index}`, 'Bash', { command })]),
        result(s, USE_CWD, `t-${s}-${index}`, 'ok'),
      ]),
    ]);
  }
  const report = scanLogs({ root });
  assert.deepEqual(row(report, 'couch-handover', 'use').cli, { 'couch-handover export': { calls: 1, errors: 0, outputBytes: { p50: 2, p95: 2 } } });
  assert.deepEqual(Object.keys(row(report, 'couch-report', 'use').cli).sort(), ['couch-report explain', 'couch-report lint']);
});

const REPORT = '/x/couch-report/scripts/cli.mjs';
const CLI_TABLE = [
  ['couch-handover', [['couch-handover', 'export']]],
  ['couch-handover --session s', [['couch-handover', 'export']]],
  ['couch-handover list --provider claude', [['couch-handover', 'list']]],
  ['time couch-handover --session s', [['couch-handover', 'export']]],
  ['time env A=1 nice -n 5 timeout 10 couch-handover list', [['couch-handover', 'list']]],
  ['command nohup couch-toss status', [['couch-toss', 'status']]],
  ['env -i couch-handover list', []],
  ['env -u X couch-toss status', []],
  ['nice couch-toss status; timeout -k 3 10 couch-toss status', []],
  ['eval couch-toss run; eval "couch-toss status"', []],
  ['if couch-toss status; then echo ok; fi', []],
  ['FOO=1 exec /usr/local/bin/couch-handover list', [['couch-handover', 'list']]],
  ['cd x && couch-handover list | head -5', [['couch-handover', 'list']]],
  ['out=$(couch-handover --session s 2>&1)', [['couch-handover', 'export']]],
  ['echo `couch-toss status`', [['couch-toss', 'status']]],
  ['echo "$(couch-handover list)" "`couch-toss status`"', []],
  ['couch-handover session s', []],
  ['cat <<EOF\ncouch-handover\nnode /x/couch-prose/check.mjs --rules\nEOF', []],
  ["cat <<'EOF' > notes.md\ncouch-handover list\nEOF\ncouch-handover", [['couch-handover', 'export']]],
  ['cat <<-EOF\n\tcouch-handover\n\tEOF\necho done', []],
  ['echo "couch-handover list" && echo \'couch-toss run\'', []],
  ['echo "docs: couch-handover list; node /x/couch-prose/check.mjs"', []],
  ['# couch-handover list\necho hi', []],
  ['cat couch-handover/SKILL.md && cd couch-handover', []],
  [`node ${REPORT} lint r.json`, [['couch-report', 'lint']]],
  [`time node --no-warnings ${REPORT} --json fix r.json 2>&1 | tail -5`, [['couch-report', 'fix']]],
  [`S="node ${REPORT}"; $S lint r.json && $S fix r.json`, [['couch-report', 'lint'], ['couch-report', 'fix']]],
  [`export S='node ${REPORT}'\n"$S" export r.json; \${S} lint r.json`, [['couch-report', 'lint']]],
  ['T=/x/target/release/couch-toss; "$T" status; "${T}" hook', [['couch-toss', 'status'], ['couch-toss', 'hook']]],
  ['T=couch-prose; "$T" check; \'$T\' status', []],
  ['couch-toss status; $T run', [['couch-toss', 'status']]],
  [`S="node ${REPORT}"`, []],
  ['T=/x/target/release/couch-toss; $T run --x; $T hook', [['couch-toss', 'run'], ['couch-toss', 'hook']]],
  ['./target/release/couch-toss status && couch-toss help', [['couch-toss', 'status']]],
  ['node /x/couch-prose/check.mjs --rules && node /x/couch-prose/check.mjs draft.md', [['couch-prose', 'rules'], ['couch-prose', 'check']]],
  ['node /x/couch-review/scripts/sync.mjs plan; node /x/couch-review/scripts/build.mjs', [['couch-review', 'plan'], ['couch-review', 'page-build']]],
  ["bash -c 'node /x/couch-prose/check.mjs draft.md'", [['couch-prose', 'check']]],
  ['sh -c "couch-toss status && couch-handover list"', [['couch-toss', 'status'], ['couch-handover', 'list']]],
  ["zsh -lc 'couch-toss hook'", [['couch-toss', 'hook']]],
  ['f() { couch-toss run; }; f', []],
  ['node other.mjs couch-handover', []],
  ['constructor list', []],
];

test('CLI invocations are recognised only at command positions', () => {
  for (const [command, expected] of CLI_TABLE) {
    assert.deepEqual(cliCalls(command).map(({ skill, subcommand }) => [skill, subcommand]), expected, command);
  }
});

test('activations without an accepted prompt and activations in subagent logs start the segment', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'scan-since-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const s = 'sess-since-6e1d';
  const lines = [
    prompt(s, USE_CWD, 'start'),
    assistant(s, USE_CWD, 'req-s0', usage(1, 1), [{ type: 'text', text: 'before' }]),
  ];
  const since = clock + 500;
  lines.push(
    assistant(s, USE_CWD, 'req-s1', usage(2, 1), [toolUse('t-s', 'Skill', { skill: 'couch-review' })]),
    assistant(s, USE_CWD, 'req-s2', usage(3, 1), [{ type: 'text', text: 'after' }]),
  );
  const sub = 'sess-sub-4f8b';
  const subLines = [
    prompt(sub, USE_CWD, 'start'),
    assistant(sub, USE_CWD, 'req-p0', usage(4, 1), [{ type: 'text', text: 'main' }]),
  ];
  const subagent = [
    { ...assistant(sub, USE_CWD, 'req-p1', usage(5, 1), [toolUse('t-p', 'Bash', { command: 'node /x/couch-prose/check.mjs draft.md' })]), isSidechain: true },
    { ...assistant(sub, USE_CWD, 'req-p2', usage(6, 1), [{ type: 'text', text: 'later' }]), isSidechain: true },
  ];
  writeSession(root, USE_PROJECT, s, lines);
  writeSession(root, USE_PROJECT, sub, subLines, subagent);

  const sinceReport = scanLogs({ root, since });
  assert.equal(row(sinceReport, 'couch-review', 'use').requests.sum, 1);
  assert.deepEqual(row(sinceReport, 'couch-review', 'use').segments.byActivation, { skill: 1 });
  assert.equal(row(sinceReport, 'unattributed', 'use'), undefined);

  const full = scanLogs({ root });
  const proseRow = row(full, 'couch-prose', 'use');
  assert.equal(proseRow.requests.sum, 1);
  assert.deepEqual(proseRow.segments.byActivation, { cli: 1 });
  assert.equal(proseRow.cli['couch-prose check'].calls, 1);
});

test('a segment that began before --since keeps its activation and counts only in-period usage', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'scan-cross-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const s = 'sess-cross-7d3e';
  const lines = [
    prompt(s, USE_CWD, 'start'),
    assistant(s, USE_CWD, 'req-x0', usage(1, 1), [toolUse('t-x0', 'Skill', { skill: 'couch-report' })]),
    result(s, USE_CWD, 't-x0', 'loaded'),
  ];
  const since = clock + 500;
  lines.push(
    assistant(s, USE_CWD, 'req-x1', usage(2, 1), [toolUse('t-x1', 'Read', { file_path: 'a.txt' })]),
    result(s, USE_CWD, 't-x1', 'abcd'),
    assistant(s, USE_CWD, 'req-x2', usage(3, 1), [{ type: 'text', text: 'done' }]),
  );
  writeSession(root, USE_PROJECT, s, lines);
  const report = scanLogs({ root, since });
  const reportRow = row(report, 'couch-report', 'use');
  assert.equal(reportRow.requests.sum, 2);
  assert.equal(reportRow.segments.total, 1);
  assert.deepEqual(reportRow.toolCalls, { Read: 1 });
  assert.equal(reportRow.toolResultBytes.sum, 4);
  assert.equal(row(report, 'unattributed', 'use'), undefined);
});

test('an activating Skill call and its result count in the segment while its request stays pre-activation', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'scan-activator-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const s = 'sess-act-3b8f';
  writeSession(root, USE_PROJECT, s, [
    prompt(s, USE_CWD, 'start'),
    assistant(s, USE_CWD, 'req-k0', usage(1, 1), [toolUse('t-k0', 'Skill', { skill: 'couch-report' })]),
    result(s, USE_CWD, 't-k0', 'abcdef'),
    assistant(s, USE_CWD, 'req-k1', usage(2, 1), [{ type: 'text', text: 'done' }]),
  ]);
  const reportRow = row(scanLogs({ root }), 'couch-report', 'use');
  assert.equal(reportRow.requests.sum, 1);
  assert.equal(reportRow.preActivation.requests, 1);
  assert.deepEqual(reportRow.toolCalls, { Skill: 1 });
  assert.equal(reportRow.toolResultBytes.sum, 6);
});

test('files and sessions with only records after --until are not counted', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'scan-until-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const s = 'sess-until-1a5c';
  writeSession(root, USE_PROJECT, s, [prompt(s, USE_CWD, 'start'), assistant(s, USE_CWD, 'req-u0', usage(1, 1), [{ type: 'text', text: 'ok' }])]);
  const until = clock + 500;
  const before = scanLogs({ root, until });
  const later = 'sess-until-9e2b';
  writeSession(root, USE_PROJECT, later, [prompt(later, USE_CWD, 'start'), assistant(later, USE_CWD, 'req-u1', usage(1, 1), [{ type: 'text', text: 'ok' }])]);
  const after = scanLogs({ root, until });
  assert.equal(before.files, 1);
  assert.equal(before.sessions, 1);
  assert.deepEqual(after, before);
});

test('a resumed file holding only copied in-period records still counts toward coverage', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'scan-resume-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const first = 'sess-resume-1a5c';
  const copied = [prompt(first, USE_CWD, 'start'), assistant(first, USE_CWD, 'req-r0', usage(1, 1), [{ type: 'text', text: 'ok' }])];
  writeSession(root, USE_PROJECT, first, copied);
  const second = 'sess-resume-9e2b';
  writeSession(root, USE_PROJECT, second, copied);
  const report = scanLogs({ root });
  assert.equal(report.files, 2);
  assert.equal(report.sessions, 2);
  assert.equal(report.duplicateEntries, 2);
  assert.equal(report.rows.reduce((total, item) => total + item.requests.sum, 0), 1);
  const future = scanLogs({ root, until: clock - 1e9 });
  assert.equal(future.files, 0);
  assert.equal(future.sessions, 0);
});

test('a request after copied records in a resumed file keeps the skill of the copied turn', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'scan-resume-turn-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const first = 'sess-resume-turn-4d1e';
  const copied = [
    prompt(first, USE_CWD, 'write the report'),
    assistant(first, USE_CWD, 'req-t1', usage(1, 1), [toolUse('t-t1', 'Skill', { skill: 'couch-report' })]),
    result(first, USE_CWD, 't-t1', 'loaded'),
    assistant(first, USE_CWD, 'req-t2', usage(1, 1), [{ type: 'text', text: 'ok' }]),
  ];
  writeSession(root, USE_PROJECT, first, copied);
  const second = 'sess-resume-turn-8b2f';
  writeSession(root, USE_PROJECT, second, [...copied, assistant(second, USE_CWD, 'req-t3', usage(1, 1), [{ type: 'text', text: 'ok' }])]);
  const report = scanLogs({ root });
  assert.equal(report.duplicateEntries, 4);
  assert.equal(report.rows.reduce((total, item) => total + item.requests.sum, 0), 2);
  assert.equal(row(report, 'unattributed', 'use'), undefined);
  assert.equal(row(report, 'couch-report', 'use').requests.sum, 2);
  assert.equal(row(report, 'couch-report', 'use').segments.total, 1);
});

test('an in-period request after copied records counts when the original session is before --since', (t) => {
  const root = mkdtempSync(join(tmpdir(), 'scan-resume-since-'));
  t.after(() => rmSync(root, { recursive: true, force: true }));
  const first = 'sess-resume-since-2c7a';
  const copied = [
    prompt(first, USE_CWD, 'write the report'),
    assistant(first, USE_CWD, 'req-v1', usage(1, 1), [toolUse('t-v1', 'Skill', { skill: 'couch-report' })]),
    result(first, USE_CWD, 't-v1', 'loaded'),
  ];
  writeSession(root, USE_PROJECT, first, copied);
  const since = clock + 500;
  const second = 'sess-resume-since-6e9d';
  writeSession(root, USE_PROJECT, second, [...copied, assistant(second, USE_CWD, 'req-v2', usage(1, 1), [{ type: 'text', text: 'ok' }])]);
  const report = scanLogs({ root, since });
  assert.equal(report.sessions, 1);
  assert.equal(report.rows.reduce((total, item) => total + item.requests.sum, 0), 1);
  assert.equal(row(report, 'couch-report', 'use').requests.sum, 1);
});

test('a failing scan prints a path-free diagnostic', () => {
  const missing = join(tmpdir(), 'scan-missing-root-3c7a');
  const run = spawnSync(process.execPath, [script, '--root', missing], { encoding: 'utf8' });
  assert.equal(run.status, 1);
  assert.match(run.stderr, /^scan-logs: scan failed \(E[A-Z0-9]+\)\n$/);
  assert.ok(!run.stderr.includes('scan-missing-root-3c7a') && !run.stderr.includes('scan-logs.mjs'));
});

test('segment outcomes count user interruptions, tool errors and the seconds from activation to the last request', () => {
  const root = mkdtempSync(join(tmpdir(), 'scan-outcome-'));
  const s = 'sess-outcome-3a9c';
  const c = '/fixture-home/alpha/outcome';
  clock = Date.parse('2026-11-03T10:00:00.000Z');
  const entries = [
    prompt(s, c, '<command-name>/couch-prose</command-name>'),
    assistant(s, c, 'o-1', usage(1, 1), [toolUse('o-t1', 'Bash', { command: 'node couch-prose/check.mjs text.md' })]),
    result(s, c, 'o-t1', 'failed', true),
    assistant(s, c, 'o-2', usage(1, 1), [{ type: 'text', text: 'done' }]),
    prompt(s, c, '[Request interrupted by user]'),
    prompt(s, c, '<command-name>/couch-prose</command-name>'),
    assistant(s, c, 'o-3', usage(1, 1), [{ type: 'text', text: 'ok' }]),
  ];
  mkdirSync(join(root, '-fixture-home-alpha-outcome'));
  writeFileSync(join(root, '-fixture-home-alpha-outcome', `${s}.jsonl`), jsonl(entries));
  const row = scanLogs({ root }).rows.find((candidate) => candidate.skill === 'couch-prose' && candidate.bucket === 'use');
  assert.equal(row.segments.total, 2);
  assert.equal(row.outcomes.interrupted, 1);
  assert.equal(row.outcomes.withToolError, 1);
  assert.deepEqual([row.outcomes.seconds.p50, row.outcomes.seconds.p95], [1, 3]);
  rmSync(root, { recursive: true, force: true });
});
