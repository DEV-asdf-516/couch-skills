#!/usr/bin/env node
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { chmodSync, cpSync, existsSync, mkdirSync, mkdtempSync, readFileSync, realpathSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';

const USAGE = 'usage: node tools/token-audit/bench.mjs --base <dir> --head <dir> [--handover-base <bin> --handover-head <bin>] [--toss-base <bin> --toss-head <bin>] [--repeat <N>] [--json]';
const PROJECT_URL = 'https://chatgpt.com/g/g-p-0123456789abcdef/project';
const SESSION = 'bench-session';
const CHILD_NOTE = 'context cost of the browser child is not observable offline; it comes only from the probe runs';

const STUB = String.raw`import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
const [log, control] = process.argv.slice(2, 4);
const args = process.argv.slice(4);
appendFileSync(log, JSON.stringify({ args: args.length, bytes: args.reduce((sum, arg) => sum + Buffer.byteLength(arg), 0) }) + '\n');
const input = JSON.parse(args[args.indexOf('-p') + 1]);
const text = readFileSync(join(process.cwd(), input.request_id + '-request.txt'), 'utf8');
const plan = existsSync(control) ? JSON.parse(readFileSync(control, 'utf8')) : {};
const doc = text.slice(text.lastIndexOf('\nv: 1\n') + 1);
const field = (name) => new RegExp('^' + name + ': (.*)$', 'm').exec(doc)[1];
const identity = ['run_id', 'round', 'request_id', 'snapshot_id'].map((name) => name + ': ' + field(name)).join('\n');
const rows = (name, header, list) => (list.length ? name + '[' + list.length + ']{' + header + '}:\n' + list.map((row) => '  ' + row).join('\n') : name + ': []');
const step = (plan.rounds ?? [])[Number(field('round')) - 1] ?? {};
let reply = 'v: 1\ntype: SESSION_READY\n' + identity + '\n';
if (field('type') !== 'SESSION_INIT') {
  const table = /^artifacts\[\d+\]\{[^}]*\}:\n((?:  .*\n?)*)/m.exec(doc);
  const artifacts = table ? table[1].trimEnd().split('\n').map((row) => row.trim().split(',')[0]) : [];
  const findings = step.findings ?? [];
  reply = ['v: 1', 'type: REVIEW_RESPONSE', identity, 'verdict: ' + (findings.length ? 'CHANGES_REQUESTED' : 'APPROVE'),
    rows('findings', 'id,severity,path,line,issue,fix', findings.map((id) => id + ',P2,code.txt,1,' + plan.issue + ' ' + id + ',' + plan.fix + ' ' + id)),
    rows('resolved', 'id,status', (step.resolved ?? []).map((id) => id + ',RESOLVED')), 'requests: []',
    rows('verification', 'artifact_id,status,method', artifacts.map((id) => id + ',INSPECTED,PATCH_REVIEW'))].join('\n') + '\n';
}
writeFileSync(join(process.env.COUCH_TOSS_REPLIES, input.request_id + '-reply.txt'), reply);
const label = input.composer_label;
const result = { status: 'DONE', failed_step: null, sent: input.start_at === 'wait_reply' ? 0 : 1, project_name: input.project_name,
  account_label: input.account_label ?? 'Bench Pro', chat_url: input.chat_url ?? 'https://chatgpt.com/g/g-p-0123456789abcdef-reviews/c/bench-1',
  model_label: input.model_label, label_before_send: label, label_after_send: label, label_after_reply: label, visible_options: [] };
const events = [{ type: 'system', subtype: 'init', mcp_servers: [{ name: 'claude-in-chrome', status: 'connected' }] },
  { type: 'assistant', message: { content: [{ type: 'tool_use', id: 't1', name: 'mcp__claude-in-chrome__navigate', input: {} }] } },
  { type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 't1', content: [{ type: 'text', text: 'page' }] }] } }];
if (!step.fail) events.push({ type: 'assistant', message: { content: [{ type: 'tool_use', id: 't2', name: 'StructuredOutput', input: result }] } });
events.push({ type: 'result', result: 'done' });
process.stdout.write(events.map((event) => JSON.stringify(event)).join('\n') + '\n');
`;

function lineCount(text) {
  return text ? text.split('\n').length - (text.endsWith('\n') ? 1 : 0) : 0;
}

function exec(program, args, { cwd, env, input = '' } = {}) {
  const started = process.hrtime.bigint();
  const run = spawnSync(program, args, { cwd, env, input, encoding: 'utf8', maxBuffer: 1 << 28 });
  const ms = Number(process.hrtime.bigint() - started) / 1e6;
  const stdout = run.stdout ?? '';
  const stderr = run.stderr ?? '';
  return { status: run.status, started: !run.error, stdout, ms, bytes: Buffer.byteLength(stdout) + Buffer.byteLength(stderr), lines: lineCount(stdout) + lineCount(stderr) };
}

const digest = (text) => createHash('sha256').update(text).digest('hex').slice(0, 12);

function tally(results) {
  return {
    calls: results.length,
    bytes: results.reduce((sum, run) => sum + run.bytes, 0),
    lines: results.reduce((sum, run) => sum + run.lines, 0),
    status: results.at(-1).status,
    ms: Math.round(results.reduce((sum, run) => sum + (run.ms ?? 0), 0)),
  };
}

function scratch(t, prefix) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), prefix)));
  t.cleanup.push(dir);
  return dir;
}

const REPORT_SIZES = [30, 150];

function violatingReport(fixture, count) {
  const report = structuredClone(fixture);
  report.actions[1].do = '{e:ent-step}  단계 구간별 소요 시간 측정';
  for (let i = 0; i < count; i++) {
    report.findings.push({ id: `f-bench-${i}`, kind: 'status', claim: `{e:ent-batch} 상태 ${String.fromCharCode(0xac00 + i)}`, conditions: [], certainty: 'observed', evidenceRefs: [], actionRefs: ['a-cache'] });
  }
  return report;
}

function reportRows(t, tree, label, fixture) {
  const skill = 'couch-report';
  const scenarios = [...REPORT_SIZES.map((size) => `fix-loop-${size}`), 'render-text'];
  if (!existsSync(join(tree, 'couch-report/node_modules'))) {
    return scenarios.map((scenario) => ({ skill, scenario, tree: label, skipped: 'couch-report/node_modules is missing in this tree' }));
  }
  const cli = join(tree, 'couch-report/scripts/cli.mjs');
  const env = { PATH: process.env.PATH, HOME: scratch(t, 'bench-home-'), COUCH_REPORT_HOME: scratch(t, 'bench-report-home-') };
  const skillText = readFileSync(join(tree, 'couch-report/SKILL.md'), 'utf8');
  const procedure = /^4\. `S fix /m.test(skillText) ? ['fix'] : ['lint', 'fix', 'lint'];
  const rows = REPORT_SIZES.map((size) => {
    const path = join(scratch(t, 'bench-ws-'), 'report.json');
    writeFileSync(path, JSON.stringify(violatingReport(fixture, size), null, 2));
    const frozen = exec(process.execPath, [cli, 'freeze', path], { env });
    if (frozen.status !== 0) return { skill, scenario: `fix-loop-${size}`, tree: label, failed: 'freeze failed' };
    const runs = procedure.map((command) => exec(process.execPath, [cli, command, path], { env }));
    const lint = exec(process.execPath, [cli, 'lint', path, '--json'], { env }).stdout.replaceAll(path, '<report>');
    return { skill, scenario: `fix-loop-${size}`, tree: label, ...tally(runs), result: digest(readFileSync(path, 'utf8') + lint) };
  });
  const items = ['RENDER-001', 'RENDER-002', 'RENDER-003'].flatMap((ruleId) =>
    [320, 390, 1440].flatMap((viewport) => ['light', 'dark'].map((theme) => ({ ruleId, viewport, theme, message: `${ruleId.toLowerCase()} synthetic failure` }))),
  );
  items.push({ ruleId: 'INPUT', message: 'render check incomplete: synthetic timeout' });
  const script = `
    const { diagnostic, formatResult, makeResult } = await import(${JSON.stringify(pathToFileURL(join(tree, 'couch-report/scripts/lib/rules.mjs')).href)});
    const items = ${JSON.stringify(items)};
    const found = items.map((item) => diagnostic(item.ruleId, '/bench/out/report.html', { message: item.ruleId === 'INPUT' ? item.message : item.viewport + 'px ' + item.theme + ': ' + item.message, field: 'render' }));
    process.stdout.write(formatResult(makeResult('export', found, { states: { renderCheck: 'FAIL' } })) + '\\n');`;
  const render = exec(process.execPath, ['--input-type=module', '-e', script], { env });
  const covered = items.every((item) => render.stdout.includes(item.ruleId) && (!item.viewport || (render.stdout.includes(String(item.viewport)) && render.stdout.includes(item.theme))));
  rows.push({ skill, scenario: 'render-text', tree: label, ...tally([render]), result: covered ? 'every rule, viewport and theme named' : 'a rule, viewport or theme is missing' });
  return rows;
}

function proseText(hits) {
  const subjects = Array.from({ length: 40 }, (_, i) => `${i + 1}번 배치`);
  return subjects.map((subject, i) => (i < hits ? `요약하면 ${subject} 작업이 끝났습니다.` : `${subject} 작업은 금요일에 끝났습니다.`)).join('\n') + '\n';
}

function proseRows(t, tree, label, files) {
  const check = join(tree, 'couch-prose/check.mjs');
  const env = { PATH: process.env.PATH };
  const rules = exec(process.execPath, [check, '--rules'], { env });
  const rows = [{ skill: 'couch-prose', scenario: 'rules', tree: label, ...tally([rules]), stdout: rules.stdout }];
  rows[0].result = digest(rows[0].stdout ?? '');
  for (const [hits, file] of files) {
    const run = exec(process.execPath, [check, file], { env });
    const found = [...run.stdout.matchAll(/^(PROSE-\d+) \S+:(\d+) ("[^"\n]*")/gm)].map((match) => match.slice(1).join(' ')).sort();
    rows.push({ skill: 'couch-prose', scenario: `check-${hits}`, tree: label, ...tally([run]), result: `${found.length} hits ${digest(found.join('\n'))}` });
  }
  return rows;
}

function reviewWorkspace(t, tree, count) {
  const work = scratch(t, 'bench-review-');
  for (const name of ['couch-review', 'couch-comments']) cpSync(join(tree, name), join(work, name), { recursive: true });
  const repo = join(work, 'repo');
  const env = { PATH: process.env.PATH, HOME: join(work, 'home'), GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: '/dev/null' };
  mkdirSync(env.HOME);
  execFileSync('git', ['init', '-q', repo], { env });
  execFileSync('git', ['-c', 'user.name=bench', '-c', 'user.email=bench@example.invalid', '-c', 'commit.gpgsign=false', 'commit', '-q', '--allow-empty', '-m', 'init'], { cwd: repo, env });
  const names = Array.from({ length: count }, (_, i) => `src/file-${String(i).padStart(3, '0')}.txt`);
  mkdirSync(join(repo, 'src'));
  for (const name of names) writeFileSync(join(repo, name), 'first\n');
  const sync = (command, input) => exec(process.execPath, [join(work, 'couch-review/scripts/sync.mjs'), repo, command], { env, input });
  return { repo, names, sync };
}

function reviewRows(t, tree, label) {
  const large = reviewWorkspace(t, tree, 112);
  large.sync('build');
  for (const name of large.names) writeFileSync(join(large.repo, name), 'second\n');
  const planned = large.sync('plan');
  const queries = planned.stdout.split('\n').filter((line) => /db_query/.test(line)).join('\n');
  const rows = [{ skill: 'couch-review', scenario: 'plan-112', tree: label, ...tally([planned]), result: `db_query ${digest(queries)}` }];
  const first = reviewWorkspace(t, tree, 3);
  const plan = first.sync('plan');
  const runs = [plan];
  if (/then remap/.test(plan.stdout)) runs.push(first.sync('remap', ''));
  const built = first.sync('build');
  runs.push(built);
  rows.push({ skill: 'couch-review', scenario: 'first-publish', tree: label, ...tally(runs), result: `build exit ${built.status} ${digest(built.stdout.replaceAll(first.repo, '<repo>').replace(/\d+(\.\d+)?\s?ms/g, '<ms>'))}` });
  return rows;
}

function handoverRows(t, bins) {
  const home = scratch(t, 'bench-handover-');
  for (let i = 0; i < 200; i++) {
    const id = `s-${String(i).padStart(3, '0')}`;
    const time = new Date(Date.UTC(2026, 4, 1, 0, i)).toISOString();
    const row = { type: 'user', uuid: `${id}-u0`, parentUuid: null, sessionId: id, timestamp: time, version: '2.1.300', cwd: '/work/demo', isSidechain: false, message: { role: 'user', content: 'hello' }, origin: { kind: 'human' } };
    mkdirSync(join(home, 'claude/projects/-work-demo'), { recursive: true });
    writeFileSync(join(home, `claude/projects/-work-demo/${id}.jsonl`), `${JSON.stringify(row)}\n`);
  }
  mkdirSync(join(home, 'home'));
  mkdirSync(join(home, 'work'));
  const env = { HOME: join(home, 'home'), CLAUDE_CONFIG_DIR: join(home, 'claude'), CODEX_HOME: join(home, 'codex') };
  return Object.entries(bins).map(([label, bin]) => {
    const row = { skill: 'couch-handover', scenario: 'list-200', tree: label };
    const run = exec(bin, ['list'], { cwd: join(home, 'work'), env });
    if (!run.started) return { ...row, skipped: 'the couch-handover binary could not be started' };
    const json = exec(bin, ['list', '--format', 'json'], { cwd: join(home, 'work'), env }).stdout;
    const shown = run.stdout.split('\n').map((line) => line.split('\t')[2]).filter((id) => /^s-\d{3}$/.test(id ?? ''));
    return { ...row, ...tally([run]), result: `json ${digest(json)}`, shown };
  });
}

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

function tossRow(t, bin, label, scenario, mode) {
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

const EXPECTED_STATUS = {
  'couch-report fix-loop-30': 1, 'couch-report fix-loop-150': 1, 'couch-report render-text': 0,
  'couch-prose rules': 0, 'couch-prose check-0': 0, 'couch-prose check-5': 1, 'couch-prose check-40': 1,
  'couch-review plan-112': 0, 'couch-review first-publish': 0, 'couch-handover list-200': 0,
};

export function runBench({ base, head, handoverBase, handoverHead, tossBase, tossHead }) {
  const t = { cleanup: [] };
  try {
    const trees = { base: resolve(base), head: resolve(head) };
    const fixture = JSON.parse(readFileSync(join(trees.head, 'couch-report/tests/fixtures/perf.json'), 'utf8'));
    const proseDir = scratch(t, 'bench-prose-');
    const proseFiles = [0, 5, 40].map((hits) => {
      const file = join(proseDir, `text-${String(hits).padStart(2, '0')}.md`);
      writeFileSync(file, proseText(hits));
      return [hits, file];
    });
    const rows = [];
    for (const [label, tree] of Object.entries(trees)) rows.push(...reportRows(t, tree, label, fixture));
    for (const [label, tree] of Object.entries(trees)) rows.push(...proseRows(t, tree, label, proseFiles));
    for (const [label, tree] of Object.entries(trees)) rows.push(...reviewRows(t, tree, label));
    if (handoverBase && handoverHead) rows.push(...handoverRows(t, { base: resolve(handoverBase), head: resolve(handoverHead) }));
    else rows.push(...['base', 'head'].map((tree) => ({ skill: 'couch-handover', scenario: 'list-200', tree, skipped: '--handover-base and --handover-head were not given' })));
    for (const scenario of TOSS_SCENARIOS) {
      for (const [label, bin] of Object.entries({ base: tossBase, head: tossHead })) {
        if (!tossBase || !tossHead) {
          rows.push({ skill: 'couch-toss', scenario, tree: label, skipped: '--toss-base and --toss-head were not given' });
          continue;
        }
        const first = tossRow(t, resolve(bin), label, scenario);
        rows.push(first.ledgerReads > 0 ? { ...first, read: 'cat' } : first);
        if (first.ledgerReads > 0) rows.push(tossRow(t, resolve(bin), label, scenario, 'grep'));
      }
    }
    for (const row of rows) {
      const expected = EXPECTED_STATUS[`${row.skill} ${row.scenario}`];
      if (expected !== undefined && !row.skipped && !row.failed && row.status !== expected) row.failed = `exit ${row.status}, expected ${expected}`;
    }
    for (const row of rows.filter((candidate) => candidate.skill === 'couch-toss' && !candidate.skipped && !candidate.failed)) {
      row.result = row.derived ? row.outcome : `${row.outcome} rounds ${row.verifyRounds} resolved ${row.resolved}`;
    }
    for (const row of rows) {
      const group = rows.filter((other) => other.skill === row.skill && other.scenario === row.scenario && other.result !== undefined);
      if (row.result === undefined || group.length < 2) continue;
      row.same = group.every((other) => other.result === row.result);
      if (row.shown) {
        const base = group.find((other) => other.tree === 'base')?.shown ?? [];
        row.same &&= row.shown.length > 0 && row.shown.every((id, index) => base[index] === id);
      }
    }
    for (const row of rows) {
      delete row.shown;
      delete row.stdout;
    }
    return rows;
  } finally {
    for (const dir of t.cleanup) rmSync(dir, { recursive: true, force: true });
  }
}

const COLUMNS = ['skill', 'scenario', 'tree', 'read', 'calls', 'inBytes', 'bytes', 'lines', 'carried', 'ledgerReads', 'ledgerBytes', 'dueBytes', 'status', 'outcome', 'same', 'ms'];

function formatMarkdown(rows) {
  const cell = (value) => (value === undefined || value === null ? '-' : String(value));
  const lines = rows.map((row) => {
    const child = row.childArgs === undefined ? '' : `child args ${row.childArgs}, ${row.childArgBytes} bytes; ${row.childNote}`;
    const note = row.skipped ?? row.failed ?? (row.derived ? 'derived from the printed action; the rotation itself is not driven' : child);
    return `| ${[...COLUMNS.map((key) => row[key]), note || undefined].map(cell).join(' | ')} |`;
  });
  const header = [...COLUMNS, 'note'];
  return [`| ${header.join(' | ')} |`, `|${header.map(() => '---').join('|')}|`, ...lines, ''].join('\n');
}

const OPTIONS = { '--base': 'base', '--head': 'head', '--handover-base': 'handoverBase', '--handover-head': 'handoverHead', '--toss-base': 'tossBase', '--toss-head': 'tossHead', '--repeat': 'repeat' };

export function repeatBench(options, times) {
  const runs = Array.from({ length: times }, () => runBench(options));
  const key = (row) => [row.skill, row.scenario, row.tree, row.read ?? ''].join('|');
  return runs[0].map((row) => {
    if (row.ms === undefined) return row;
    const samples = runs.map((rows) => rows.find((other) => key(other) === key(row))?.ms).filter((ms) => ms !== undefined).sort((a, b) => a - b);
    const stable = runs.every((rows) => rows.find((other) => key(other) === key(row))?.bytes === row.bytes);
    return { ...row, ms: samples[Math.floor(samples.length / 2)], samples: samples.length, stable };
  });
}

function parseOptions(argv) {
  const options = { json: false };
  for (let index = 0; index < argv.length; index++) {
    if (argv[index] === '--json') {
      options.json = true;
      continue;
    }
    const name = OPTIONS[argv[index]];
    if (!name || argv[index + 1] === undefined) return null;
    options[name] = argv[++index];
  }
  if (options.repeat !== undefined && !/^[1-9]\d*$/.test(options.repeat)) return null;
  return options.base && options.head ? options : null;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const options = parseOptions(process.argv.slice(2));
  if (!options) {
    process.stderr.write(`${USAGE}\n`);
    process.exit(2);
  }
  let rows;
  try {
    rows = repeatBench(options, Number(options.repeat ?? 1));
  } catch (error) {
    const code = typeof error?.code === 'string' && /^E[A-Z0-9]+$/.test(error.code) ? error.code : 'unknown';
    process.stderr.write(`bench: run failed (${code})\n`);
    process.exit(1);
  }
  process.stdout.write(options.json ? `${JSON.stringify(rows, null, 2)}\n` : formatMarkdown(rows));
}
