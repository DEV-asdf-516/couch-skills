import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { basename, join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { parseDocument } from '../scripts/lib/document.mjs';
import { fontFaceCss } from '../scripts/lib/fonts.mjs';
import { buildReport } from '../scripts/lib/pipeline.mjs';
import { renderHtml } from '../scripts/lib/render-html.mjs';
import { loadRules, runChecks } from '../scripts/lib/rules.mjs';
import { freeze } from '../scripts/lib/workspace.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
process.env.COUCH_REPORT_HOME = mkdtempSync(join(tmpdir(), 'couch-report-home-'));
const { rules, profile } = await loadRules();
const fixture = (name) => JSON.parse(readFileSync(join(root, `tests/fixtures/${name}.json`), 'utf8'));
const bothFormats = (report) => ({ ...report, document: { ...report.document, output: { ...report.document.output, formats: ['html', 'md'] } } });

function workspace(report) {
  const path = join(mkdtempSync(join(tmpdir(), 'couch-report-render-')), 'report.json');
  writeFileSync(path, JSON.stringify(report, null, 2));
  assert.equal(freeze(path).status, 'ok');
  return path;
}

const ALLOWED_TAGS = new Set(['html', 'head', 'meta', 'title', 'style', 'body', 'main', 'h1', 'h2', 'h3', 'p', 'ul', 'ol', 'li', 'a', 'br', 'strong', 'code', 'q', 'span', 'div', 'table', 'caption', 'thead', 'tbody', 'tr', 'th', 'td', 'dl', 'dt', 'dd', 'figure', 'figcaption', 'svg', 'g', 'rect', 'text']);
const ALLOWED_CLASSES = new Set(['meta', 'table-wrap', 'num', 'text', 'label', 'jump']);
const metricPattern = new RegExp(rules.find((r) => r.id === 'DESIGN-005').patterns.metric, 'u');

for (const name of ['perf', 'purchase', 'approval', 'flow']) {
  test(`${name}: two builds are byte-identical and parse back without STRUCT or DESIGN diagnostics`, async () => {
    const report = bothFormats(fixture(name));
    const first = await buildReport(workspace(report));
    const second = await buildReport(workspace(report));
    assert.equal(first.status, 'ok', JSON.stringify(first.diagnostics));
    assert.deepEqual(first.outputs.map((f) => basename(f)), [`${report.document.name}.html`, `${report.document.name}.md`]);
    for (const [i, file] of first.outputs.entries()) {
      const bytes = readFileSync(file);
      assert.ok(bytes.equals(readFileSync(second.outputs[i])), `${file} differs between builds`);
      assert.doesNotMatch(bytes.toString('utf8'), /\b20\d\d-\d\d-\d\dT\d\d:/);
      const doc = parseDocument(file, bytes.toString('utf8'));
      const { diagnostics } = await runChecks({ kind: doc.kind, file, doc }, 'static');
      assert.deepEqual(diagnostics.filter((d) => /^(STRUCT|DESIGN|CHART)-/.test(d.ruleId)), []);
      const bodyStrongs = doc.strongs.filter((s) => s.context === 'body');
      assert.ok(bodyStrongs.length > 0);
      for (const strong of bodyStrongs) assert.match(strong.text, metricPattern);
    }
  });
}

test('HTML holds only allowed components, bolds only key values and draws dl borders', () => {
  const report = fixture('perf');
  const html = renderHtml(report, profile);
  const doc = parseDocument('perf.html', html);
  for (const element of doc.elements) {
    assert.ok(ALLOWED_TAGS.has(element.tag), `unexpected <${element.tag}>`);
    for (const cls of (element.attrs.class ?? '').split(/\s+/).filter(Boolean)) assert.ok(ALLOWED_CLASSES.has(cls), `unexpected class ${cls}`);
  }
  const strongs = doc.elements.filter((e) => e.tag === 'strong').map((e) => e.node.childNodes.map((n) => n.value).join(''));
  assert.deepEqual([...new Set(strongs)].sort(), ['180ms', '240ms', '25%']);
  assert.ok(!strongs.includes('62%'), 'a metric without key stays regular weight');
  const bordered = (type) =>
    doc.rules.some((r) => (r.selector ?? '').split(',').some((s) => s.trim() === type) && r.decls.some((d) => /^border-(right|bottom|top|left)$/.test(d.property)));
  assert.ok(bordered('dt') && bordered('dd') && bordered('dl'), 'dl rows and columns carry borders');
  assert.match(html, /<dl><dt>조치<\/dt><dd>.*<\/dd><dt>예상 효과<\/dt>/);
  assert.match(html, /<meta name="generator" content="couch-report \d+\.\d+\.\d+">/);
  assert.doesNotMatch(html, /data-theme="dark"|prefers-color-scheme/);
  assert.doesNotMatch(html, /claude:search/);
});

test('a finding links to its action only when the action sits in another subsection', async () => {
  const same = bothFormats(fixture('perf'));
  assert.doesNotMatch(renderHtml(same, profile), /<span>조치<\/span>|→/);
  assert.match(renderHtml(same, profile), /<span class="jump"><span>상세<\/span><a href="#/);

  const moved = bothFormats(fixture('perf'));
  const finding = moved.findings.find((f) => f.id === 'f-step-share');
  const target = moved.sections.flatMap((s) => s.subsections).find((sub) => sub.id === 'sub-trend');
  finding.actionRefs = [target.actionRef];
  moved.actions.find((a) => a.id === target.actionRef).findingRefs.push(finding.id);
  const built = await buildReport(workspace(moved));
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
  const [html, md] = built.outputs.map((file) => readFileSync(file, 'utf8'));
  assert.equal(html.match(/<span class="jump"><span>조치<\/span>/g).length, 1);
  assert.equal(md.match(/→ 대응:/g).length, 1);

  const structure = async (source) => {
    const doc = parseDocument('moved.html', source);
    const { diagnostics } = await runChecks({ kind: doc.kind, file: 'moved.html', doc }, 'static');
    return { doc, ids: diagnostics.map((d) => d.ruleId) };
  };
  const parsed = await structure(html);
  assert.ok(!parsed.ids.some((id) => /^(STRUCT|DESIGN)-/.test(id)), parsed.ids.join());
  assert.ok(!parsed.doc.sentences.some((s) => /^(조치|상세)/.test(s.text)), 'chip text is not prose');
  const wrongText = html.replace(/(<span>조치<\/span><a href="[^"]+">)[^<]+/, '$19-9. 없는 절');
  assert.ok((await structure(wrongText)).ids.includes('STRUCT-007'));
  const unlinked = html.replace(/<span class="jump"><span>조치<\/span><a href="[^"]+">[^<]+<\/a><\/span>/, '');
  assert.ok(!(await structure(unlinked)).ids.includes('STRUCT-007'), 'a finding without an action link is allowed');
});

test('a money effect is labelled 예상 절감 and other effects 예상 효과', () => {
  const html = renderHtml(fixture('purchase'), profile);
  assert.match(html, /<dt>예상 절감<\/dt>/);
  assert.doesNotMatch(html, /<dt>예상 효과<\/dt>/);
  assert.match(renderHtml(fixture('approval'), profile), /<dt>예상 효과<\/dt>/);
});

test('dark theme and artifact target add the dark palette, artifact adds claude:search', () => {
  const report = fixture('perf');
  const dark = renderHtml({ ...report, document: { ...report.document, output: { ...report.document.output, theme: 'dark' } } }, profile);
  assert.match(dark, /<html lang="ko" data-theme="dark">/);
  assert.match(dark, /:root\[data-theme="dark"\] \{ --bg: #121212;/);
  const artifact = renderHtml({ ...report, document: { ...report.document, output: { ...report.document.output, target: 'artifact' } } }, profile);
  assert.match(artifact, /<meta name="viewport"/);
  assert.match(artifact, /<meta name="claude:search" content="정산 배치 처리 성능 분석\. couch-report 보고서">/);
  assert.match(artifact, /@media \(prefers-color-scheme: dark\) \{ :root:not\(\[data-theme="light"\]\)/);
  assert.match(artifact, /<html lang="ko">/);
});

test('fonts embed only the subsets and weights the text uses', () => {
  const latin = fontFaceCss('abc', [400]);
  const korean = fontFaceCss('abc 가', [400, 700]);
  assert.ok(latin.files.length >= 1 && latin.files.every((f) => f.endsWith('-400-normal.woff2')));
  assert.ok(korean.files.length > latin.files.length);
  assert.ok(korean.files.some((f) => f.endsWith('-700-normal.woff2')));
  assert.match(latin.css, /src:url\(data:font\/woff2;base64,/);
  assert.doesNotMatch(latin.css, /url\(\.\/files/);
});

test('a key metric holding a sentence or no key value fails DESIGN-005 and a prose table cell fails STRUCT-010', async () => {
  const sentenceKey = fixture('perf');
  sentenceKey.metrics[0].raw = '처리 시간이 크게 줄어든 상태';
  const noKey = fixture('perf');
  for (const item of [...noKey.metrics, ...noKey.calculations]) delete item.key;
  const longCell = fixture('perf');
  longCell.tables[0].rows[0].cells[0] = '이전 기간에는 처리 지연이 반복되어 별도 점검이 필요한 상태였음.';
  for (const [report, ruleId] of [[sentenceKey, 'DESIGN-005'], [noKey, 'DESIGN-005'], [longCell, 'STRUCT-010']]) {
    const result = await buildReport(workspace(report));
    assert.equal(result.status, 'fail');
    assert.ok(result.diagnostics.some((d) => d.ruleId === ruleId), JSON.stringify(result.diagnostics));
    assert.deepEqual(result.outputs, []);
  }
});

test('a text column accepts sentence cells in the report and in the rendered html and markdown', async () => {
  const report = bothFormats(fixture('perf'));
  report.tables[0].columns[0].kind = 'text';
  report.tables[0].rows[0].cells[0] = '이전 기간에는 처리 지연이 반복됐나요?';
  const result = await buildReport(workspace(report));
  assert.ok(!result.diagnostics.some((d) => d.ruleId === 'STRUCT-010'), JSON.stringify(result.diagnostics));
  const html = readFileSync(result.outputs.find((f) => f.endsWith('.html')), 'utf8');
  assert.match(html, /<td class="text">이전 기간에는 처리 지연이 반복됐나요\?<\/td>/);
  const mixed = bothFormats(fixture('perf'));
  mixed.tables[0].columns.push({ id: 'col-note', label: '비고', kind: 'text' });
  for (const row of mixed.tables[0].rows) row.cells.push('처리 지연 원인은 아직 확인하지 않았나요?');
  const mixedHtml = readFileSync((await buildReport(workspace(mixed))).outputs.find((f) => f.endsWith('.html')), 'utf8');
  assert.match(mixedHtml, /<td class="label">이전 기간<\/td>/);
  assert.doesNotMatch(html.replace(/<td class="text">[^<]*<\/td>/g, ''), /class="label"/);
  const label = bothFormats(fixture('perf'));
  label.tables[0].rows[0].cells[0] = '이전 기간에는 처리 지연이 반복됐나요?';
  const failed = await buildReport(workspace(label));
  assert.ok(failed.diagnostics.some((d) => d.ruleId === 'STRUCT-010'));
});

test('cli build exits 0 with one line and 2 without a baseline', () => {
  const dir = mkdtempSync(join(tmpdir(), 'couch-report-render-'));
  const path = join(dir, 'report.json');
  writeFileSync(path, JSON.stringify(fixture('approval')));
  const run = () => spawnSync(process.execPath, [join(root, 'scripts/cli.mjs'), 'build', path], { encoding: 'utf8', env: process.env });
  const missing = run();
  assert.equal(missing.status, 2);
  assert.match(missing.stdout, /freeze/);
  assert.equal(freeze(path).status, 'ok');
  const built = run();
  assert.equal(built.status, 0, built.stdout);
  assert.equal(built.stdout, 'build: ok directives=0\n');
  assert.ok(readFileSync(join(dir, '.couch-report/build/문서 승인 현황.md'), 'utf8').startsWith('# 문서 승인 현황\n'));
});
