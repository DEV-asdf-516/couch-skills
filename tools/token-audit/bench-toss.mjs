import { execFileSync } from 'node:child_process';
import { chmodSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { exec, lineCount, scratch } from './bench-runtime.mjs';

const CHILD_NOTE = 'context cost of the browser child is not observable offline; it comes only from the probe runs';

const PROJECT_URL = 'https://chatgpt.com/g/g-p-0123456789abcdef/project';
const SESSION = 'bench-session';

const STUB = readFileSync(new URL('./fixtures/claude.mjs', import.meta.url), 'utf8');

function transcript(repo) {
  const base = { sessionId: SESSION, timestamp: '2026-01-05T09:00:00.000Z', version: '2.1.340', cwd: repo, isSidechain: false };
  const lines = [
    { type: 'mode', sessionId: SESSION, mode: 'default' },
    { ...base, type: 'attachment', uuid: 'b1', parentUuid: null, attachment: { type: 'environment', content: 'bench' } },
    { ...base, type: 'user', uuid: 'b2', parentUuid: 'b1', origin: { kind: 'human' }, turnOrigin: 'human', message: { role: 'user', content: '<command-message>couch-toss</command-message>\n<command-name>/couch-toss</command-name>\n<command-args>chatgpt</command-args>' } },
    { ...base, type: 'user', uuid: 'b3', parentUuid: 'b2', isMeta: true, message: { role: 'user', content: 'skill text' } },
    { ...base, type: 'assistant', uuid: 'b4', parentUuid: 'b3', message: { role: 'assistant', id: 'm-b4', model: 'claude-opus-5-5', content: [{ type: 'tool_use', id: 'toolu_run', name: 'Bash', input: { command: 'couch-toss run chatgpt' } }], usage: { input_tokens: 10, cache_creation_input_tokens: 20000, cache_read_input_tokens: 0, output_tokens: 90 } } },
  ];
  return lines.map((line) => JSON.stringify(line)).join('\n') + '\n';
}

function tossWorkspace(t, bin) {
  const dir = scratch(t, 'bench-toss-');
  for (const name of ['home/.claude', 'bin', 'repo']) mkdirSync(join(dir, name), { recursive: true });
  const program = (name, body) => {
    writeFileSync(join(dir, 'bin', name), `#!/bin/sh\n${body}\n`);
    chmodSync(join(dir, 'bin', name), 0o755);
  };
  const git = execFileSync('/usr/bin/env', ['which', 'git'], { encoding: 'utf8' }).trim();
  program('git', `exec '${git}' "$@"`);
  for (const name of ['osascript', 'open', 'pbcopy', 'pbpaste']) program(name, `echo ${name} >> '${join(dir, 'others')}'`);
  writeFileSync(join(dir, 'stub.mjs'), STUB);
  program('claude', `exec '${process.execPath}' '${join(dir, 'stub.mjs')}' '${join(dir, 'stub.log')}' '${join(dir, 'control.json')}' "$@"`);
  writeFileSync(join(dir, 'home/.claude/settings.json'), '{"autoCompactWindow": 1000000}');
  const repo = join(dir, 'repo');
  const env = { HOME: join(dir, 'home'), PATH: join(dir, 'bin'), CLAUDE_CODE_SESSION_ID: SESSION, CLAUDE_CODE_AUTO_COMPACT_WINDOW: '1000000' };
  const gitRun = (...args) => execFileSync(join(dir, 'bin/git'), ['-c', 'user.name=bench', '-c', 'user.email=bench@example.invalid', '-c', 'commit.gpgsign=false', ...args], { cwd: repo, env });
  gitRun('init', '-q');
  writeFileSync(join(dir, 'excludes'), '');
  gitRun('config', 'core.excludesFile', join(dir, 'excludes'));
  writeFileSync(join(repo, 'code.txt'), 'first\n');
  gitRun('add', '.');
  gitRun('commit', '-qm', 'base');
  writeFileSync(join(repo, 'code.txt'), 'second\n');
  writeFileSync(join(dir, 'transcript.jsonl'), transcript(repo));
  const toss = (args, input = 'null') => exec(bin, args, { cwd: repo, env, input });
  toss(['setup', 'chatgpt', '--project-url', PROJECT_URL, '--project-name', 'Reviews', '--accept-terms-risk']);
  const hook = JSON.stringify({ session_id: SESSION, transcript_path: join(dir, 'transcript.jsonl'), cwd: repo, permission_mode: 'default', hook_event_name: 'PreToolUse', tool_name: 'Bash', tool_input: { command: 'couch-toss run chatgpt' }, tool_use_id: 'toolu_run' });
  const session = [];
  const call = (args, input) => {
    const run = toss(args, input);
    const typed = ['couch-toss', ...args].join(' ');
    session.push({ ...run, inBytes: Buffer.byteLength(typed) + Buffer.byteLength(input ?? '') });
    return run;
  };
  const read = (ledger, findings, mode) => {
    const text = readFileSync(ledger, 'utf8');
    const output = mode === 'grep' ? text.split('\n').filter((line) => findings.some((id) => line.startsWith(`  ${id},`))).map((line) => `${line}\n`).join('') : text;
    const typed = mode === 'grep' ? `grep -E "^  (${findings.join('|')})," '${ledger}'` : `cat '${ledger}'`;
    session.push({ status: 0, stdout: output, ms: 0, bytes: Buffer.byteLength(output), lines: lineCount(output), inBytes: Buffer.byteLength(typed), ledgerRead: true });
  };
  const control = (plan) => writeFileSync(join(dir, 'control.json'), JSON.stringify(plan));
  const drive = () => {
    for (let step = 0; step < 16; step++) {
      toss(['hook'], hook);
      const run = call(['run', 'chatgpt']);
      if (!run.stdout.startsWith('{')) return { run, action: null };
      const action = JSON.parse(run.stdout);
      if (action.action === 'VERIFY_FINDINGS') return { run, action };
      if (action.action === 'DEFINE_SCOPE') {
        const scope = { goal: 'bench', criteria: ['correct'], paths: ['.'], checks: [{ name: 'unit', command: ['/usr/bin/true'] }] };
        call(['scope', '--confirm', '--run', action.run], JSON.stringify(scope));
      }
      for (const check of action.checks ?? []) call(['check', check, '--run', action.run]);
    }
    return { run: session.at(-1), action: null };
  };
  const stubStarts = () => (existsSync(join(dir, 'stub.log')) ? readFileSync(join(dir, 'stub.log'), 'utf8').trim().split('\n').map((line) => JSON.parse(line)) : []);
  const others = () => existsSync(join(dir, 'others'));
  const edit = (text) => writeFileSync(join(repo, 'code.txt'), text);
  return { session, call, read, control, drive, stubStarts, others, edit };
}

const ids = (from, to) => Array.from({ length: to - from + 1 }, (_, i) => `R${String(from + i).padStart(2, '0')}`);

const FILLER = 'the changed branch skips the guard so the value stays empty and a later call reads a stale entry ';
const sized = (bytes) => FILLER.repeat(Math.ceil(bytes / FILLER.length)).slice(0, bytes).trim();
// p50 field sizes (bytes) of the 26 findings in this repository's own couch-toss ledgers; numbers only
export const FIELD_BYTES = { issue: 382, fix: 205, evidence: 298 };

const TOSS_PLANS = {
  normal: [{ findings: ids(1, 3) }, { resolved: ids(1, 3) }],
  'multi-round': [{ findings: ids(1, 3) }, { findings: ids(1, 2), resolved: ['R03'] }, { findings: ['R01'], resolved: ['R02'] }, { resolved: ['R01'] }],
  large: [{ findings: ids(1, 30) }, { findings: ids(29, 30), resolved: ids(1, 28) }, { resolved: ids(29, 30) }],
  repeat: [{ findings: ids(1, 3) }, { resolved: ids(1, 3) }],
  failure: [{ findings: ids(1, 3) }, { fail: true }],
};
export const TOSS_SCENARIOS = [...Object.keys(TOSS_PLANS), 'resume'];

function carried(calls) {
  return calls.reduce((sum, run, index) => sum + (run.inBytes + run.bytes) * (calls.length - 1 - index), 0);
}

function tossPath(t, bin, scenario, mode) {
  const ws = tossWorkspace(t, bin);
  ws.control({ rounds: TOSS_PLANS[scenario === 'resume' ? 'normal' : scenario], issue: sized(FIELD_BYTES.issue), fix: sized(FIELD_BYTES.fix) });
  let { run, action } = ws.drive();
  if (!action) return { ws, failed: 'the run did not reach VERIFY_FINDINGS' };
  const from = ws.session.length - 1;
  const actions = [action];
  const started = process.hrtime.bigint();
  for (let edits = 1; action && edits <= 8; edits++) {
    if (scenario === 'repeat') ws.call(['run', 'chatgpt']);
    if (!action.due) ws.read(action.ledger, action.findings, mode);
    ws.edit(`edit ${edits}\n`);
    for (const id of action.findings) ws.call(['resolve', id, 'FIXED', '--run', action.run, '--evidence', `${id}: ${sized(FIELD_BYTES.evidence)}`]);
    ({ run, action } = ws.drive());
    if (action) actions.push(action);
  }
  const ms = Math.round(Number(process.hrtime.bigint() - started) / 1e6);
  return { ws, run, actions, calls: ws.session.slice(from), ms };
}

export function tossRow(t, bin, label, scenario, mode) {
  const row = { skill: 'couch-toss', scenario, tree: label, ...(mode ? { read: mode } : {}) };
  const path = tossPath(t, bin, scenario, mode);
  const starts = path.ws.stubStarts();
  if (path.ws.others()) return { ...row, failed: 'a program other than the stub claude was started' };
  if (starts.length === 0) return { ...row, failed: 'the stub claude was not the program that ran' };
  if (path.failed) return { ...row, failed: path.failed };
  const { calls, actions } = path;
  const report = path.run.stdout;
  const outcome = /^결과: (\S+)/m.exec(report)?.[1] ?? 'NONE';
  if (outcome === 'NONE') return { ...row, failed: 'the path ended without a report' };
  if (calls.some((run) => run.ledgerRead && run.bytes === 0)) return { ...row, failed: 'a ledger read returned nothing' };
  const resolved = /해결 (\d+)건/.exec(report)?.[1];
  const ledgerReads = calls.filter((run) => run.ledgerRead);
  const result = {
    ...row, calls: calls.length, inBytes: calls.reduce((sum, run) => sum + run.inBytes, 0), bytes: calls.reduce((sum, run) => sum + run.bytes, 0),
    lines: calls.reduce((sum, run) => sum + run.lines, 0), carried: carried(calls), ledgerReads: ledgerReads.length, ledgerBytes: ledgerReads.reduce((sum, run) => sum + run.bytes, 0),
    dueBytes: actions.reduce((sum, action) => sum + (action.due ? Buffer.byteLength(JSON.stringify(action.due)) : 0), 0),
    verifyRounds: actions.length, outcome, resolved: resolved === undefined ? null : Number(resolved), ms: path.ms, childStarts: starts.length, stubOnly: true,
  };
  if (scenario === 'normal') Object.assign(result, { childArgs: starts[0].args, childArgBytes: starts[0].bytes, childNote: CHILD_NOTE });
  if (scenario !== 'resume') return result;
  const [first] = actions;
  const promptBytes = Buffer.byteLength(JSON.stringify(first));
  const reads = calls.filter((run) => run.ledgerRead).slice(0, 1);
  const readBytes = reads.reduce((sum, run) => sum + run.inBytes + run.bytes, 0);
  const readOutput = reads.reduce((sum, run) => sum + run.bytes, 0);
  return { skill: 'couch-toss', scenario, tree: label, ...(mode ? { read: mode } : {}), derived: true, calls: reads.length, bytes: promptBytes + readBytes, promptActionBytes: promptBytes, ledgerReads: reads.length, ledgerBytes: readOutput, dueInPrompt: Boolean(first.due), outcome, stubOnly: true, childStarts: starts.length };
}
