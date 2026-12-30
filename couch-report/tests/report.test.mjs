import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { lintReport } from '../scripts/lib/pipeline.mjs';
import { parseSentence } from '../scripts/lib/report.mjs';
import { freeze, initWorkspace } from '../scripts/lib/workspace.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
process.env.COUCH_REPORT_HOME = mkdtempSync(join(tmpdir(), 'couch-report-home-'));
const fixture = (name = 'perf') => JSON.parse(readFileSync(join(root, `tests/fixtures/${name}.json`), 'utf8'));

function workspace(report, { frozen = true } = {}) {
  const path = join(mkdtempSync(join(tmpdir(), 'couch-report-ws-')), 'report.json');
  writeFileSync(path, typeof report === 'string' ? report : JSON.stringify(report, null, 2));
  if (frozen) assert.equal(freeze(path).status, 'ok');
  return path;
}

const ids = (result) => result.diagnostics.map((d) => d.ruleId);

test('parseSentence reads typed tokens and doubled braces', () => {
  assert.deepEqual(parseSentence('{e:ent-a} 처리 {m:m.1}, {{x}} {c:c_1}{l:s1}{q:q1}'), [
    { type: 'entity', id: 'ent-a' },
    { type: 'text', value: ' 처리 ' },
    { type: 'metric', id: 'm.1' },
    { type: 'text', value: ', {x} ' },
    { type: 'calculation', id: 'c_1' },
    { type: 'link', id: 's1' },
    { type: 'quote', id: 'q1' },
  ]);
  for (const bad of ['{x:a}', '{m:}', '{m:a', 'a } b', '{m: a}']) assert.throws(() => parseSentence(bad), /offset/);
});

test('the three domain fixtures pass lint', async () => {
  for (const name of ['perf', 'purchase', 'approval']) {
    const result = await lintReport(workspace(fixture(name)));
    assert.equal(result.status, 'ok', `${name}: ${JSON.stringify(result.diagnostics)}`);
  }
});

test('a status finding without actionRefs passes PROSE-011, an action that does not name its finding fails it', async () => {
  const report = fixture();
  const bare = fixture();
  bare.findings[0].actionRefs = [];
  const result = await lintReport(workspace(bare));
  assert.ok(!ids(result).includes('PROSE-011'), JSON.stringify(result.diagnostics));
  const action = report.actions.find((a) => a.id === report.findings[0].actionRefs[0]);
  action.findingRefs = action.findingRefs.filter((ref) => ref !== report.findings[0].id).concat(action.findingRefs.length > 1 ? [] : [report.findings[1].id]);
  const unlinked = await lintReport(workspace(report));
  assert.ok(ids(unlinked).includes('PROSE-011'), JSON.stringify(unlinked.diagnostics));
});

test('graph defects each yield one STRUCT-013', async () => {
  const dangling = fixture();
  dangling.actions[0].entityRefs = ['ent-missing'];
  const duplicate = fixture();
  duplicate.entities.push({ id: 'm-time-after', text: '보조 배치', kind: 'name' });
  const cyclic = fixture();
  cyclic.metrics[0].partOf = 'm-time-after';
  cyclic.metrics[1].partOf = 'm-time-before';
  for (const report of [dangling, duplicate, cyclic]) {
    const result = await lintReport(workspace(report));
    assert.deepEqual(ids(result), ['STRUCT-013'], JSON.stringify(result.diagnostics));
  }
});

test('an unknown attribute fails the schema with exit 2 at its line', () => {
  const report = fixture();
  report.findings[1].badge = '주의';
  const text = JSON.stringify(report, null, 2);
  const line = text.split('\n').findIndex((l) => l.includes('"badge"')) + 1;
  const path = workspace(fixture());
  writeFileSync(path, text);
  const run = spawnSync(process.execPath, [join(root, 'scripts/cli.mjs'), 'lint', path], { encoding: 'utf8' });
  assert.equal(run.status, 2);
  assert.match(run.stdout, new RegExp(`^INPUT ${line}:\\d+ schema: unknown attribute "badge" \\[badge\\]$`, 'm'));
});

test('a source with only a locator explains the two alternatives once', () => {
  const report = fixture();
  delete report.sources[0].file;
  const result = freeze(workspace(report, { frozen: false }));
  assert.deepEqual(ids(result), ['INPUT']);
  assert.equal(result.diagnostics[0].astPath, '/sources/0');
  assert.match(result.diagnostics[0].message, /either "file" or "url"/);
});

test('an unknown top-level node and a bad token are input errors', async () => {
  const unknown = fixture();
  unknown.kpiTiles = [];
  const path = workspace(fixture());
  writeFileSync(path, JSON.stringify(unknown, null, 2));
  const result = await lintReport(path);
  assert.equal(result.status, 'error');
  assert.equal(result.diagnostics[0].field, 'kpiTiles');
  const token = fixture();
  token.findings[0].claim = '{x:ent-batch} 처리';
  const tokenPath = workspace(fixture());
  writeFileSync(tokenPath, JSON.stringify(token, null, 2));
  const tokenResult = await lintReport(tokenPath);
  assert.equal(tokenResult.status, 'error');
  assert.deepEqual(ids(tokenResult), ['INPUT']);
  assert.ok(tokenResult.diagnostics[0].line > 0);
  assert.equal(tokenResult.diagnostics[0].astPath, '/findings/0/claim');
});

test('every report command without a valid baseline stops naming freeze', async () => {
  const path = workspace(fixture(), { frozen: false });
  const missing = await lintReport(path);
  assert.equal(missing.status, 'error');
  assert.equal(missing.diagnostics.length, 1);
  assert.match(missing.diagnostics[0].message, /freeze/);
  freeze(path);
  writeFileSync(join(path, '..', '.couch-report', 'baseline.json'), '{"metrics":');
  const broken = await lintReport(path);
  assert.equal(broken.diagnostics.length, 1);
  assert.match(broken.diagnostics[0].message, /freeze/);
});

test('freeze writes once, refuses a second write and --reselect replaces', () => {
  const path = workspace(fixture(), { frozen: false });
  const baselinePath = join(path, '..', '.couch-report', 'baseline.json');
  assert.equal(freeze(path).status, 'ok');
  const first = readFileSync(baselinePath, 'utf8');
  const baseline = JSON.parse(first);
  assert.equal(baseline.reselected, false);
  assert.deepEqual(baseline.metrics['m-time-before'], {
    raw: '240ms', value: '240', sign: '+', unit: 'ms', period: '2026-09', subject: 'ent-batch', certainty: 'observed',
  });
  assert.equal(baseline.entities['ent-step'], 'settle-step-lookup');
  assert.deepEqual(baseline.findings['f-step-share'], { certainty: 'estimated', conditions: ['단계별 시간은 표본 실행 기준 추정'] });
  const again = freeze(path);
  assert.equal(again.status, 'error');
  assert.equal(readFileSync(baselinePath, 'utf8'), first);
  assert.equal(freeze(path, { reselect: true }).status, 'ok');
  assert.equal(JSON.parse(readFileSync(baselinePath, 'utf8')).reselected, true);
});

test('freeze of an invalid report writes nothing', () => {
  const report = fixture();
  report.metrics[0].value = 'two hundred';
  const path = workspace(report, { frozen: false });
  assert.equal(freeze(path).status, 'error');
  assert.equal(existsSync(join(path, '..', '.couch-report', 'baseline.json')), false);
});

test('init creates the workspace and registers it once', () => {
  const dir = join(mkdtempSync(join(tmpdir(), 'couch-report-init-')), 'report-a');
  const { reportPath } = initWorkspace(dir);
  assert.equal(reportPath, join(dir, 'report.json'));
  assert.ok(existsSync(join(dir, '.couch-report')) && existsSync(join(dir, 'out')));
  assert.equal(JSON.parse(readFileSync(reportPath, 'utf8')).document.name, 'report-a');
  assert.equal(freeze(reportPath).status, 'ok');
  const registry = JSON.parse(readFileSync(join(process.env.COUCH_REPORT_HOME, 'registry.json'), 'utf8'));
  assert.deepEqual(registry.workspaces[realpathSync(dir)], { sessions: [], stale: false });
  assert.throws(() => initWorkspace(dir), /already exists/);
});
