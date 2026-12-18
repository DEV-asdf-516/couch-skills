import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import Ajv2020 from 'ajv/dist/2020.js';

const root = fileURLToPath(new URL('..', import.meta.url));
const home = mkdtempSync(join(tmpdir(), 'couch-report-home-'));
const fixture = () => JSON.parse(readFileSync(join(root, 'tests/fixtures/perf.json'), 'utf8'));
const validateJson = new Ajv2020().compile(JSON.parse(readFileSync(join(root, 'schemas/diagnostic.schema.json'), 'utf8')));

function cli(args, env = {}) {
  const run = spawnSync(process.execPath, [join(root, 'scripts/cli.mjs'), ...args], {
    encoding: 'utf8',
    env: { ...process.env, COUCH_REPORT_HOME: home, ...env },
  });
  return { code: run.status, lines: run.stdout.trimEnd().split('\n'), stdout: run.stdout };
}

function frozen(report) {
  const path = join(mkdtempSync(join(tmpdir(), 'couch-report-ws-')), 'report.json');
  writeFileSync(path, JSON.stringify(report, null, 2));
  assert.equal(cli(['freeze', path]).code, 0);
  return path;
}

function checkJson(path, count) {
  const run = cli(['lint', path, '--json']);
  const result = JSON.parse(run.stdout);
  assert.ok(validateJson(result), JSON.stringify(validateJson.errors));
  assert.equal(result.diagnostics.length, count);
  assert.deepEqual(Object.keys(result), ['command', 'status', 'diagnostics', 'states']);
  return { run, result };
}

test('passing lint prints one line and exits 0', () => {
  const path = frozen(fixture());
  const run = cli(['lint', path]);
  assert.equal(run.code, 0);
  assert.deepEqual(run.lines, ['lint: ok directives=0']);
  const { run: jsonRun, result } = checkJson(path, 0);
  assert.equal(jsonRun.code, 0);
  assert.equal(result.status, 'ok');
  assert.equal(result.states.staticCheck, 'PASS');
});

test('three violations print one line each plus a summary', () => {
  const report = fixture();
  report.findings[0].evidenceRefs = ['m-missing-1', 'm-missing-2', 'm-missing-3'];
  const path = frozen(report);
  const run = cli(['lint', path]);
  assert.equal(run.code, 1);
  assert.deepEqual(run.lines.slice(0, 1), [`file ${path}`]);
  assert.equal(run.lines.length, 5);
  for (const line of run.lines.slice(1, 4)) assert.match(line, /^STRUCT-013 \d+:\d+ dangling reference m-missing-\d \[evidenceRefs\]$/);
  assert.equal(run.lines[4], 'lint: FAIL errors=3 directives=0');
  assert.equal(checkJson(path, 3).result.status, 'fail');
});

test('more than 80 violations are cut at 80 lines with a remainder count', () => {
  const report = fixture();
  for (let i = 0; i < 85; i++) {
    report.findings.push({
      id: `f-extra-${i}`,
      kind: 'status',
      claim: `{e:ent-batch} 상태 ${String.fromCharCode(0xac00 + i)}입니다`,
      conditions: [],
      certainty: 'observed',
      evidenceRefs: [],
      actionRefs: [],
    });
  }
  const path = frozen(report);
  const run = cli(['lint', path]);
  assert.equal(run.code, 1);
  assert.equal(run.lines.length, 83);
  assert.equal(run.lines.filter((line) => line.startsWith('file ')).length, 1);
  assert.equal(run.lines[0], `file ${path}`);
  assert.ok(run.lines.slice(1, 81).every((line) => /^PROSE-001 \d+:\d+ /.test(line)), run.lines.slice(1, 4).join('\n'));
  assert.ok(run.lines.every((line, i) => i === 0 || !line.includes(path)));
  assert.equal(run.lines[81], '... 5 more');
  assert.equal(run.lines[82], 'lint: FAIL errors=85 directives=0');
  checkJson(path, 85);
});

test('unknown command and bad usage exit 2', () => {
  const unknown = cli(['nonsense']);
  assert.equal(unknown.code, 2);
  assert.equal(unknown.lines[0], 'file -');
  assert.match(unknown.lines[1], /^INPUT 0:0 unknown command/);
  assert.equal(cli(['lint']).code, 2);
  assert.equal(cli(['lint', 'a.json', '--force']).code, 2);
});

test('a skipped required rule never passes', () => {
  const path = frozen(fixture());
  const run = cli(['lint', path], { COUCH_REPORT_FAULT: 'skip-rule:STRUCT-013' });
  assert.equal(run.code, 2);
  assert.match(run.stdout, /required rule STRUCT-013 was not executed/);
});

test('explain prints exactly one rule', () => {
  const run = cli(['explain', 'STRUCT-010']);
  assert.equal(run.code, 0);
  assert.equal(run.lines[0], '## STRUCT-010');
  assert.equal(run.lines.filter((line) => line.startsWith('## ')).length, 1);
  assert.ok(run.lines.some((line) => line.startsWith('- fail: ')));
  assert.equal(cli(['explain', 'STRUCT-999']).code, 2);
});
