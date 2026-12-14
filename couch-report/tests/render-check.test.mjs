import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdtempSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { renderCheck } from '../scripts/lib/render-check.mjs';
import { renderHtml } from '../scripts/lib/render-html.mjs';
import { loadRules } from '../scripts/lib/rules.mjs';
import { freeze } from '../scripts/lib/workspace.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
process.env.COUCH_REPORT_HOME = mkdtempSync(join(tmpdir(), 'couch-report-home-'));
const { profile } = await loadRules();
const fixture = (name) => JSON.parse(readFileSync(join(root, `tests/fixtures/${name}.json`), 'utf8'));
const defects = JSON.parse(readFileSync(join(root, 'tests/fixtures/render/defects.json'), 'utf8'));
const dir = mkdtempSync(join(tmpdir(), 'couch-report-render-check-'));

function htmlFile(name, html) {
  const path = join(dir, `${name}.html`);
  writeFileSync(path, html);
  return path;
}

const withOutput = (report, output) => ({ ...report, document: { ...report.document, output: { ...report.document.output, ...output } } });

test('built domain reports pass at 320, 390 and 1440 px in light and dark', async () => {
  const cases = [
    ['perf', fixture('perf'), ['light']],
    ['purchase', fixture('purchase'), ['light']],
    ['approval', withOutput(fixture('approval'), { formats: ['html'] }), ['light']],
    ['perf-artifact', withOutput(fixture('perf'), { target: 'artifact' }), ['light', 'dark']],
    ['purchase-dark', withOutput(fixture('purchase'), { theme: 'dark' }), ['light', 'dark']],
    ['flow', withOutput(fixture('flow'), { formats: ['html'] }), ['light', 'dark']],
  ];
  for (const [name, report, themes] of cases) {
    const result = await renderCheck(htmlFile(name, renderHtml(report, profile)), { themes });
    assert.equal(result.status, 'PASS', `${name}: ${JSON.stringify(result.items)}`);
    assert.deepEqual(result.browser.viewports, [320, 390, 1440]);
    assert.deepEqual(result.browser.themes, themes);
    assert.match(result.browser.version, /^\d+\./);
  }
});

for (const defect of defects.cases) {
  test(`render defect "${defect.name}" fails ${defect.ruleId}`, async () => {
    const html = renderHtml(fixture(defects.base), profile);
    const broken = defect.pattern ? html.replace(new RegExp(defect.pattern, 'g'), defect.replace) : html.replace(defect.find, defect.replace);
    assert.notEqual(broken, html, 'defect was applied');
    const result = await renderCheck(htmlFile(defect.name.replaceAll(' ', '-'), broken), { themes: ['light'] });
    assert.equal(result.status, 'FAIL');
    assert.ok(result.items.some((item) => item.ruleId === defect.ruleId), JSON.stringify(result.items));
  });
}

test('without the browser the render check is INCOMPLETE and export exits 2', async () => {
  const empty = mkdtempSync(join(tmpdir(), 'couch-report-no-browser-'));
  const workspace = mkdtempSync(join(tmpdir(), 'couch-report-ws-'));
  const reportPath = join(workspace, 'report.json');
  writeFileSync(reportPath, JSON.stringify(fixture('perf'), null, 2));
  assert.equal(freeze(reportPath).status, 'ok');
  const run = spawnSync(process.execPath, [join(root, 'scripts/cli.mjs'), 'export', reportPath, '--json'], {
    encoding: 'utf8',
    env: { ...process.env, PLAYWRIGHT_BROWSERS_PATH: empty },
  });
  assert.equal(run.status, 2, run.stdout);
  const result = JSON.parse(run.stdout);
  assert.equal(result.states.renderCheck, 'INCOMPLETE');
  assert.ok(result.diagnostics.some((d) => d.ruleId === 'INPUT' && /render check incomplete/.test(d.message)));
  assert.deepEqual(readdirSync(join(workspace, 'out')), []);
  assert.equal(existsSync(join(workspace, '.couch-report/record.json')), false);
});
