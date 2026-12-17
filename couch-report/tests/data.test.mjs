import assert from 'node:assert/strict';
import { createHash } from 'node:crypto';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { dirname, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { evaluateCalculation } from '../scripts/lib/data.mjs';
import { add, parseDecimal, roundDecimal } from '../scripts/lib/decimal.mjs';
import { lintReport } from '../scripts/lib/pipeline.mjs';
import { freeze } from '../scripts/lib/workspace.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
process.env.COUCH_REPORT_HOME = mkdtempSync(join(tmpdir(), 'couch-report-home-'));
const fixture = (name = 'perf') => JSON.parse(readFileSync(join(root, `tests/fixtures/${name}.json`), 'utf8'));

async function lint(report, { after } = {}) {
  const path = join(mkdtempSync(join(tmpdir(), 'couch-report-ws-')), 'report.json');
  writeFileSync(path, JSON.stringify(report, null, 2));
  assert.equal(freeze(path).status, 'ok');
  if (after) {
    after(report, dirname(path));
    writeFileSync(path, JSON.stringify(report, null, 2));
  }
  const result = await lintReport(path);
  return [...new Set(result.diagnostics.map((d) => d.ruleId))].sort();
}

const metric = (report, id) => report.metrics.find((m) => m.id === id);

test('decimal arithmetic is exact and rounds by mode', () => {
  assert.deepEqual(add(parseDecimal('0.1'), parseDecimal('0.2')), parseDecimal('0.3'));
  assert.equal(roundDecimal(parseDecimal('2.5'), 0, 'half-up'), '3');
  assert.equal(roundDecimal(parseDecimal('2.5'), 0, 'half-even'), '2');
  assert.equal(roundDecimal(parseDecimal('-2.5'), 0, 'half-up'), '-3');
  assert.equal(roundDecimal(parseDecimal('-0.004'), 2, 'half-up'), '0.00');
  assert.equal(roundDecimal(parseDecimal('1.005'), 2, 'half-even'), '1.00');
});

test('pctChange from 240ms to 180ms is -25 and shows 25 with display abs', () => {
  const result = evaluateCalculation(fixture(), 'c-time-change');
  assert.equal(result.value, '-25');
  assert.equal(result.shown, '25%');
  assert.deepEqual(result.problems, []);
});

test('declared period and group comparisons pass', async () => {
  assert.deepEqual(await lint(fixture('perf')), []);
  assert.deepEqual(await lint(fixture('purchase')), []);
  const noAxis = fixture('perf');
  delete noAxis.calculations[0].axis;
  assert.deepEqual(await lint(noAxis), ['DATA-003']);
});

test('a value moved to another subject, period or unit after freeze fails DATA-001', async () => {
  for (const [key, value] of [['subject', 'ent-step'], ['period', '2026-08'], ['unit', 's']]) {
    const ids = await lint(fixture(), { after: (r) => (metric(r, 'm-time-after')[key] = value) });
    assert.ok(ids.includes('DATA-001'), `${key}: ${ids}`);
  }
  assert.deepEqual(await lint(fixture(), { after: (r) => r.metrics.splice(2, 1) }), ['DATA-001', 'STRUCT-013']);
});

test('a sum over a total and its own part is a double count', async () => {
  const report = fixture();
  report.metrics.push({
    id: 'm-step-time', raw: '110ms', value: '110', unit: 'ms', period: '2026-10', subject: 'ent-step',
    sourceRef: 'src-runlog', certainty: 'observed', partOf: 'm-time-after',
  });
  report.calculations.push({
    id: 'c-total', op: 'sum', inputs: ['m-time-after', 'm-step-time'], axis: 'group', unit: 'ms', round: { places: 0, mode: 'half-up' },
  });
  assert.deepEqual(await lint(report), ['DATA-003']);
});

test('a zero base value fails DATA-003', async () => {
  const report = fixture();
  Object.assign(metric(report, 'm-time-before'), { value: '0', raw: '0ms' });
  assert.deepEqual(await lint(report), ['DATA-003']);
});

test('typed numbers and typed entity names fail DATA-002; the entity token passes', async () => {
  assert.deepEqual(await lint(fixture(), { after: (r) => (r.actions[0].status = '대상 3건 미적용') }), ['DATA-002']);
  const typed = (r) => (r.findings[0].claim = r.findings[0].claim.replace('{e:ent-batch}', '정산 배치'));
  assert.deepEqual(await lint(fixture(), { after: typed }), ['DATA-002']);
  assert.match(fixture().findings[0].claim, /^\{e:ent-batch\}/);
});

test('raising certainty or deleting a condition after freeze fails DATA-005', async () => {
  const raised = (r) => (r.findings[1].certainty = 'observed');
  assert.deepEqual(await lint(fixture(), { after: raised }), ['DATA-005']);
  const dropped = (r) => (r.findings[1].conditions = []);
  assert.deepEqual(await lint(fixture(), { after: dropped }), ['DATA-005']);
});

test('every display of a metric comes from one value (DATA-004)', async () => {
  const literal = (r) => (r.tables[0].rows[0].cells[1] = '240');
  assert.deepEqual(await lint(fixture(), { after: literal }), ['DATA-004']);
  const conflicting = fixture();
  conflicting.metrics.push({ ...metric(conflicting, 'm-time-before'), id: 'm-time-copy', raw: '250ms', value: '250' });
  assert.deepEqual(await lint(conflicting), ['DATA-004']);
});

test('sources resolve offline with snapshot hashes and locators (DATA-006)', async () => {
  const snapshot = Array.from({ length: 61 }, (_, i) => `row ${i + 1}`).join('\n') + '\n';
  const withSnapshot = (sha, locator) => (r, dir) => {
    writeFileSync(join(dir, 'run-log.snapshot.csv'), snapshot);
    Object.assign(r.sources[0], { snapshot: 'run-log.snapshot.csv', sha256: sha, locator });
  };
  const sha = createHash('sha256').update(snapshot).digest('hex');
  assert.deepEqual(await lint(fixture(), { after: withSnapshot(sha, 'rows 2-61') }), []);
  assert.deepEqual(await lint(fixture(), { after: withSnapshot('0'.repeat(64), 'rows 2-61') }), ['DATA-006']);
  assert.deepEqual(await lint(fixture(), { after: withSnapshot(sha, 'rows 2-62') }), ['DATA-006']);
  assert.deepEqual(await lint(fixture(), { after: (r) => (r.sources[0].snapshot = 'missing.csv') }), ['DATA-006']);
});

test('a nested inline calculation with mixed units fails DATA-003', async () => {
  const report = fixture('purchase');
  report.metrics.push({ id: 'm-cap-ga2', raw: '12TB', value: '12', unit: 'TB', period: '2026-11', subject: 'ent-ga', sourceRef: 'src-quote-a', certainty: 'observed' });
  report.calculations[0] = { ...report.calculations[0], op: 'add', inputs: [{ op: 'add', inputs: ['m-cap-ga', 'm-cap-ga2'] }, 'm-price-ga'], axis: 'period' };
  assert.ok((await lint(report)).includes('DATA-003'));
});

test('reusing a frozen metric ID cannot hide a moved fact whose certainty was raised', async () => {
  const frozen = fixture('purchase');
  metric(frozen, 'm-cap-ga').certainty = 'estimated';
  const ids = await lint(frozen, {
    after: (r) => {
      const old = metric(r, 'm-cap-ga');
      r.metrics.push({ ...old, id: 'm-cap-moved', certainty: 'observed' });
      Object.assign(old, { raw: '50TB', value: '50', certainty: 'estimated' });
    },
  });
  assert.ok(ids.includes('DATA-005'), String(ids));
});

test('a finding whose items are numbered 1..n passes DATA-002 and renders as an ordered list', async () => {
  const report = fixture();
  const finding = report.findings[0];
  finding.items = ['1. 접속', '2. 검색', '3. 다운로드'];
  assert.deepEqual((await lint(report)).filter((id) => id === 'DATA-002'), []);
  const { renderHtml } = await import('../scripts/lib/render-html.mjs');
  const { loadRules } = await import('../scripts/lib/rules.mjs');
  const { profile } = await loadRules();
  const html = renderHtml(report, profile);
  assert.match(html, /<ol><li>접속<\/li><li>검색<\/li><li>다운로드<\/li><\/ol>/);
});

test('numbered items out of sequence still fail DATA-002', async () => {
  const report = fixture();
  report.findings[0].items = ['1. 접속', '3. 다운로드'];
  assert.ok((await lint(report)).includes('DATA-002'));
});
