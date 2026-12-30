import assert from 'node:assert/strict';
import { appendFileSync, existsSync, mkdtempSync, readFileSync, readdirSync, realpathSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import test from 'node:test';
import { decidePreToolUse } from '../scripts/lib/gate.mjs';
import { buildReport, checkReport, exportReport } from '../scripts/lib/pipeline.mjs';
import { freeze, initWorkspace } from '../scripts/lib/workspace.mjs';

process.env.COUCH_REPORT_HOME = mkdtempSync(join(tmpdir(), 'couch-pdf-home-'));
function workspace(formats) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'print with spaces ')));
  const { reportPath } = initWorkspace(dir);
  const report = JSON.parse(readFileSync(new URL('fixtures/perf.json', import.meta.url)));
  report.document.output = { formats, theme: 'light', target: 'artifact' };
  writeFileSync(reportPath, JSON.stringify(report));
  const frozen = freeze(reportPath);
  assert.equal(frozen.status, 'ok', JSON.stringify(frozen.diagnostics));
  return { dir, reportPath, pdf: join(dir, 'out', report.document.name + '.pdf') };
}
const send = path => decidePreToolUse({ tool_name: 'SendUserFile', tool_input: { files: [path] } });

test('a PDF-only report keeps destinations and passes the same integrity gate as HTML', async () => {
  const { dir, pdf, reportPath } = workspace(['pdf']);
  const built = await buildReport(reportPath);
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
  const result = await exportReport(reportPath);
  assert.equal(result.status, 'ok', JSON.stringify(result.diagnostics));
  assert.equal(result.states.renderCheck, 'PASS');
  assert.deepEqual(result.outputs, [pdf]);
  const bytes = readFileSync(pdf);
  assert.deepEqual(bytes, readFileSync(built.outputs[0]));
  assert.ok(bytes.toString('latin1').startsWith('%PDF-'));
  assert.match(bytes.toString('latin1'), /\/Dest\s+\/s1-1\b/);
  assert.equal(readdirSync(join(dir, 'out')).length, 1);
  assert.equal((await checkReport(reportPath)).status, 'ok');
  assert.equal((await send(pdf)).decision, 'allow');
  appendFileSync(pdf, 'changed');
  assert.equal((await send(pdf)).decision, 'deny');
  assert.equal((await checkReport(reportPath)).states.outputIntegrity, 'FAIL');
});

test('a mixed export reports exact paths and rejects a stale or unrelated PDF', async () => {
  const { dir, pdf, reportPath } = workspace(['html', 'md', 'pdf']);
  const result = await exportReport(reportPath);
  assert.equal(result.status, 'ok', JSON.stringify(result.diagnostics));
  assert.ok(result.outputs.every(existsSync));
  assert.equal(result.outputs.length, 3);
  assert.equal((await send(pdf)).decision, 'allow');
  const other = join(dir, 'out', 'handmade.pdf');
  writeFileSync(other, readFileSync(pdf));
  assert.equal((await send(other)).decision, 'deny');
  appendFileSync(reportPath, '\n');
  assert.equal((await send(pdf)).decision, 'deny');
});
