import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, mkdtempSync, readdirSync, readFileSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const home = mkdtempSync(join(tmpdir(), 'couch-report-home-'));
const fixture = (name = 'perf') => JSON.parse(readFileSync(join(root, `tests/fixtures/${name}.json`), 'utf8'));
const OUTPUT = '정산 배치 처리 성능 분석';

function packageCopy() {
  const base = mkdtempSync(join(tmpdir(), 'couch-report-pkg-'));
  const dir = join(base, 'couch-report');
  for (const shared of ['couch-comments', 'couch-prose']) cpSync(join(root, '..', shared), join(base, shared), { recursive: true });
  for (const name of ['scripts', 'rules', 'schemas', 'assets', 'package.json', 'package-lock.json']) cpSync(join(root, name), join(dir, name), { recursive: true });
  symlinkSync(join(root, 'node_modules'), join(dir, 'node_modules'));
  return dir;
}

function cli(args, { pkg = root, env = {} } = {}) {
  const run = spawnSync(process.execPath, [join(pkg, 'scripts/cli.mjs'), ...args], { encoding: 'utf8', env: { ...process.env, COUCH_REPORT_HOME: home, ...env } });
  return { code: run.status, stdout: run.stdout, json: args.includes('--json') ? JSON.parse(run.stdout) : null };
}

function workspace(report = fixture()) {
  const dir = mkdtempSync(join(tmpdir(), 'couch-report-export-'));
  writeFileSync(join(dir, 'report.json'), JSON.stringify(report, null, 2));
  return { dir, path: join(dir, 'report.json'), html: join(dir, 'out', `${OUTPUT}.html`), record: join(dir, '.couch-report/record.json') };
}

function exported(options) {
  const ws = workspace();
  assert.equal(cli(['freeze', ws.path], options).code, 0);
  const run = cli(['export', ws.path], options);
  assert.equal(run.code, 0, run.stdout);
  return ws;
}

const integrity = (ws, options) => cli(['check', ws.path, '--json'], options).json;

test('export writes out/ and a record that check accepts', () => {
  const ws = exported();
  assert.deepEqual(readdirSync(join(ws.dir, 'out')).sort(), [`${OUTPUT}.html`, `${OUTPUT}.md`]);
  const record = JSON.parse(readFileSync(ws.record, 'utf8'));
  assert.equal(record.baseline.reselected, false);
  assert.deepEqual(record.states, { staticCheck: 'PASS', renderCheck: 'PASS', outputIntegrity: 'PASS' });
  assert.ok(record.executed.includes('DESIGN-001') && record.executed.includes('DATA-001'));
  assert.equal(record.render.name, 'chromium-headless-shell');
  assert.ok(Object.keys(record.inputs).some((key) => key.startsWith('package:node_modules/@fontsource/noto-sans-kr/files/')));
  assert.doesNotMatch(JSON.stringify(record), /\d{4}-\d\d-\d\dT\d\d:/);
  assert.match(readFileSync(join(ws.dir, '.couch-report/log.jsonl'), 'utf8'), /"command":"export"/);
  const result = integrity(ws);
  assert.equal(result.status, 'ok', JSON.stringify(result.diagnostics));
  assert.deepEqual(result.states, { staticCheck: 'PASS', outputIntegrity: 'PASS', renderCheck: 'PASS' });
});

test('a Markdown-only export tracks rule groups and each shared comment source', () => {
  const pkg = packageCopy();
  const report = fixture();
  report.document.output = { ...report.document.output, formats: ['md'], target: 'artifact' };
  const ws = workspace(report);
  assert.equal(cli(['freeze', ws.path], { pkg }).code, 0);
  const run = cli(['export', ws.path], { pkg });
  assert.equal(run.code, 0, run.stdout);
  assert.equal(integrity(ws, { pkg }).status, 'ok');
  const { inputs } = JSON.parse(readFileSync(ws.record, 'utf8'));
  const groups = readdirSync(join(pkg, 'rules/groups')).map((name) => join('rules/groups', name));
  for (const file of [...groups, ...['replies.js', 'editor.js', 'composer.js'].map((name) => join('../couch-comments', name))]) {
    assert.ok(inputs[`package:${file}`], file);
  }
  const changed = join(pkg, 'rules/groups/data.json');
  writeFileSync(changed, readFileSync(changed, 'utf8') + '\n');
  assert.equal(integrity(ws, { pkg }).states.outputIntegrity, 'FAIL');
});

test('check rejects every changed input, rule, asset or output and ignores inserted pass claims', () => {
  const pkg = packageCopy();
  const ws = exported({ pkg });
  const mutations = [
    ['output file', ws.html, (text) => text.replace('</main>', '<p>추가</p></main>')],
    ['report.json', ws.path, (text) => `${text}\n`],
    ['rules.json', join(pkg, 'rules/rules.json'), (text) => text.replace('"version": "', '"version": "x')],
    ['shared prose rules', join(pkg, '../couch-prose/rules.json'), (text) => `${text}\n`],
    ['profile', join(pkg, 'rules/profiles/default.json'), (text) => text.replace('"parameters": {}', '"parameters": {"note": "x"}')],
    ['renderer asset', join(pkg, 'assets/report.css'), (text) => `${text}/* changed */\n`],
    ['pass claim in record', ws.record, (text) => text.replace('{', '{\n  "passed": true,')],
    ['pass claim in output', ws.html, (text) => text.replace('<main>', '<main>\n<!-- couch-report check: passed -->')],
  ];
  for (const [name, file, mutate] of mutations) {
    const original = readFileSync(file, 'utf8');
    writeFileSync(file, mutate(original));
    assert.notEqual(readFileSync(file, 'utf8'), original, name);
    const result = integrity(ws, { pkg });
    assert.equal(result.states.outputIntegrity, 'FAIL', name);
    assert.notEqual(result.status, 'ok', name);
    writeFileSync(file, original);
  }
  assert.equal(integrity(ws, { pkg }).status, 'ok');
});

test('an export with a required rule not executed writes no record and exits 2', () => {
  const ws = workspace();
  assert.equal(cli(['freeze', ws.path]).code, 0);
  const run = cli(['export', ws.path], { env: { COUCH_REPORT_FAULT: 'skip-rule:DATA-001' } });
  assert.equal(run.code, 2);
  assert.equal(existsSync(ws.record), false);
  assert.equal(existsSync(ws.html), false);
});

test('each decoration added to an exported file fails check and audit names the rule', () => {
  const ws = exported();
  const original = readFileSync(ws.html, 'utf8');
  const decorations = [
    ['renamed KPI tile', '</style>', '.figure-q { border: 1px solid #d9d9d9; font-size: 32px; }\n</style>', '</main>', '<div class="figure-q">240ms</div></main>', 'DESIGN-008'],
    ['badge above the title', '</style>', '</style>', '<main>', '<main>\n<p>신규</p>', 'DESIGN-008'],
    ['left accent bar', '</style>', '.row-q { border-left: 4px solid #2266cc; }\n</style>', '</main>', '<p class="row-q">가</p></main>', 'DESIGN-008'],
    ['before decoration', '</style>', 'h2::before { content: "NEW"; }\n</style>', '</main>', '</main>', 'DESIGN-008'],
    ['gradient through a variable', '</style>', ':root { --g: linear-gradient(#ffffff, #eeeeee); }\n.fx-q { background-image: var(--g); }\n</style>', '</main>', '<p class="fx-q">가</p></main>', 'DESIGN-009'],
    ['decorative SVG', '</style>', '</style>', '</main>', '<svg><circle r="4"></circle></svg></main>', 'CHART-010'],
  ];
  for (const [name, styleFind, styleReplace, bodyFind, bodyReplace, ruleId] of decorations) {
    writeFileSync(ws.html, original.replace(styleFind, styleReplace).replace(bodyFind, bodyReplace));
    const checked = integrity(ws);
    assert.equal(checked.states.outputIntegrity, 'FAIL', name);
    const audit = cli(['audit', ws.html, '--json']);
    assert.ok(audit.json.diagnostics.some((d) => d.ruleId === ruleId), `${name}: ${JSON.stringify(audit.json.diagnostics)}`);
    assert.doesNotMatch(cli(['audit', ws.html]).stdout, /: ok/);
  }
  writeFileSync(ws.html, original);
});

test('exit codes are 0, 1, 2, 2 and 2 and repeated runs are identical', () => {
  const passing = workspace();
  assert.equal(cli(['freeze', passing.path]).code, 0);
  const violating = workspace();
  const report = fixture();
  report.actions[0].status = '대상 3건 미적용';
  writeFileSync(violating.path, JSON.stringify(report, null, 2));
  assert.equal(cli(['freeze', violating.path]).code, 0);
  const malformed = workspace();
  writeFileSync(malformed.path, '{ "document": ');
  const unparsable = join(malformed.dir, 'notes.txt');
  writeFileSync(unparsable, '# 제목\n');
  const runs = [
    [['export', passing.path], 0],
    [['lint', violating.path], 1],
    [['lint', malformed.path], 2],
    [['publish', passing.path], 2],
    [['audit', unparsable], 2],
  ];
  for (const [args, code] of runs) {
    const first = cli(args);
    const firstBytes = existsSync(passing.html) ? readFileSync(passing.html) : null;
    const second = cli(args);
    assert.equal(first.code, code, `${args.join(' ')}: ${first.stdout}`);
    assert.equal(second.code, code);
    assert.equal(second.stdout, first.stdout);
    if (firstBytes) assert.ok(readFileSync(passing.html).equals(firstBytes));
  }
});

test('without a baseline every report command exits 2 naming freeze and writes nothing', () => {
  const ws = workspace();
  for (const command of ['lint', 'fix', 'build', 'check', 'export']) {
    const run = cli([command, ws.path]);
    assert.equal(run.code, 2, command);
    assert.match(run.stdout, /freeze/, command);
  }
  assert.equal(existsSync(join(ws.dir, 'out')), false);
  assert.equal(existsSync(join(ws.dir, '.couch-report')), false);
});

test('a deleted finding fails DATA-001 in lint and export; a second freeze keeps the baseline; reselect is recorded', () => {
  const ws = workspace();
  assert.equal(cli(['freeze', ws.path]).code, 0);
  const baseline = join(ws.dir, '.couch-report/baseline.json');
  const frozen = readFileSync(baseline);
  const report = fixture();
  report.findings = report.findings.filter((f) => f.id !== 'f-step-share');
  writeFileSync(ws.path, JSON.stringify(report, null, 2));
  for (const command of ['lint', 'export']) {
    const run = cli([command, ws.path, '--json']);
    assert.equal(run.code, 1, command);
    assert.ok(run.json.diagnostics.some((d) => d.ruleId === 'DATA-001'), command);
  }
  assert.equal(existsSync(ws.record), false);
  writeFileSync(ws.path, JSON.stringify(fixture(), null, 2));
  assert.equal(cli(['freeze', ws.path]).code, 2);
  assert.ok(readFileSync(baseline).equals(frozen));
  assert.equal(cli(['freeze', ws.path, '--reselect']).code, 0);
  assert.equal(cli(['export', ws.path]).code, 0);
  assert.equal(JSON.parse(readFileSync(ws.record, 'utf8')).baseline.reselected, true);
});
