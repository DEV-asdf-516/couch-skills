import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { buildReport, checkReport, exportReport } from '../scripts/lib/pipeline.mjs';
import { freeze } from '../scripts/lib/workspace.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
process.env.COUCH_REPORT_HOME = mkdtempSync(join(tmpdir(), 'couch-report-home-'));
const PNG = Buffer.from('iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mP8z8BQDwAEhQGAhKmMIQAAAABJRU5ErkJggg==', 'base64');
const SEQUENCE = 'sequenceDiagram\n  participant U as 사용자\n  participant A as 결제 API\n  U->>A: 승인 요청\n  A-->>U: 승인 결과';

function workspace(edit, { image = true } = {}) {
  const report = JSON.parse(readFileSync(join(root, 'tests/fixtures/perf.json'), 'utf8'));
  report.document.output.formats = ['html', 'md'];
  report.diagrams = [...(report.diagrams ?? []), { id: 'd-seq', title: '결제 승인 순서', kind: 'mermaid', source: SEQUENCE }];
  report.images = [{ id: 'img-1', title: '대시보드 화면', file: 'shot.png', alt: '처리 시간 대시보드 화면' }];
  const sub = report.sections[0].subsections[0];
  sub.diagramRefs = [...(sub.diagramRefs ?? []), 'd-seq'];
  sub.imageRefs = ['img-1'];
  edit?.(report);
  const dir = mkdtempSync(join(tmpdir(), 'couch-report-media-'));
  if (image) writeFileSync(join(dir, 'shot.png'), PNG);
  const path = join(dir, 'report.json');
  writeFileSync(path, JSON.stringify(report, null, 2));
  assert.equal(freeze(path).status, 'ok');
  return path;
}

test('mermaid diagrams and images render as img in HTML and as fence and image link in Markdown, byte-identical across builds', async () => {
  const first = await buildReport(workspace());
  const second = await buildReport(workspace());
  assert.equal(first.status, 'ok', JSON.stringify(first.diagnostics));
  const [html, md] = first.outputs.map((f) => readFileSync(f, 'utf8'));
  assert.deepEqual(first.outputs.map((f) => readFileSync(f, 'utf8')), second.outputs.map((f) => readFileSync(f, 'utf8')));
  assert.match(html, /<picture><source media="\(prefers-color-scheme: dark\)" srcset="data:image\/svg\+xml;base64,[^"]+"><img class="diagram" src="data:image\/svg\+xml;base64,[^"]+" alt="결제 승인 순서"><\/picture>/);
  assert.match(html, /<img src="data:image\/png;base64,[^"]+" alt="처리 시간 대시보드 화면">/);
  assert.doesNotMatch(html, /<script(?! type="application\/json")|foreignObject/);
  assert.match(md, /```mermaid\n---\ntitle: "결제 승인 순서"\n---\nsequenceDiagram\n/);
  assert.match(md, /!\[처리 시간 대시보드 화면\]\(<\.\.\/\.\.\/shot\.png> "대시보드 화면"\)|!\[처리 시간 대시보드 화면\]\(<\.\.\/shot\.png> "대시보드 화면"\)/);
});

test('every CSS variable a mermaid drawing uses is defined inside that drawing', async () => {
  const result = await buildReport(workspace());
  assert.equal(result.status, 'ok', JSON.stringify(result.diagnostics));
  const html = readFileSync(result.outputs[0], 'utf8');
  const svgs = [...html.matchAll(/data:image\/svg\+xml;base64,([^"]+)/g)].map((m) => Buffer.from(m[1], 'base64').toString('utf8'));
  assert.equal(svgs.length, 2);
  for (const svg of svgs) {
    const used = new Set([...svg.matchAll(/var\(\s*(--[\w-]+)\s*\)/g)].map((m) => m[1]));
    const defined = new Set([...svg.matchAll(/(--[\w-]+)\s*:/g)].map((m) => m[1]));
    assert.ok(used.size > 0, 'drawing uses no CSS variables; update this check if Mermaid stops using them');
    assert.deepEqual([...used].filter((name) => !defined.has(name)), []);
    assert.doesNotMatch(svg, /<svg[^>]*style="[^"]*(?:max-width|[^-]width|height)\s*:/);
  }
});

test('dark theme embeds only the dark mermaid drawing', async () => {
  const result = await buildReport(workspace((r) => (r.document.output.theme = 'dark')));
  assert.equal(result.status, 'ok', JSON.stringify(result.diagnostics));
  const html = readFileSync(result.outputs[0], 'utf8');
  assert.doesNotMatch(html, /<picture>/);
  assert.match(html, /<img class="diagram" src="data:image\/svg\+xml;base64,/);
});

test('a mermaid syntax error and a missing image file stop the build with the field to fix', async () => {
  const broken = await buildReport(workspace((r) => (r.diagrams.at(-1).source = 'flowchart LR\n  A-->')));
  assert.notEqual(broken.status, 'ok');
  assert.ok(broken.diagnostics.some((d) => d.field === 'source' && /mermaid diagram d-seq does not render/.test(d.message)), JSON.stringify(broken.diagnostics));
  const missing = await buildReport(workspace(undefined, { image: false }));
  assert.notEqual(missing.status, 'ok');
  assert.ok(missing.diagnostics.some((d) => d.field === 'file' && /image img-1 file shot\.png not found/.test(d.message)), JSON.stringify(missing.diagnostics));
});

test('an image reference to a missing image id is a dangling reference', async () => {
  const result = await buildReport(workspace((r) => (r.sections[0].subsections[0].imageRefs = ['img-x'])));
  assert.ok(result.diagnostics.some((d) => d.ruleId === 'STRUCT-013' && /img-x/.test(d.message)), JSON.stringify(result.diagnostics));
});

test('a report with a Mermaid drawing and a local image survives PDF delivery checks', async () => {
  const path = workspace(report => {
    report.document.output = { formats: ['html', 'pdf'], target: 'artifact', theme: 'light' };
  });
  const exported = await exportReport(path);
  assert.equal(exported.status, 'ok', JSON.stringify(exported.diagnostics));
  const checked = await checkReport(path);
  assert.equal(checked.status, 'ok', JSON.stringify(checked.diagnostics));
  writeFileSync(join(path, '..', 'shot.png'), 'changed');
  const stale = await checkReport(path);
  assert.equal(stale.states.outputIntegrity, 'FAIL');
  assert.ok(stale.diagnostics.some(d => d.message.includes('image:img-1 changed')));
});
