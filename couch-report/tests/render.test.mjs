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

test('an item label before a colon is bold in both formats and passes the document checks', async () => {
  const report = bothFormats(fixture('perf'));
  const entity = report.entities[0];
  report.findings[0].items = [`1. {e:${entity.id}} 접속: 화면 열기`, '2. 검색: 조건: 이름', '3. https://example.com 다운로드'];
  const built = await buildReport(workspace(report));
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
  const [html, md] = built.outputs.map((file) => readFileSync(file, 'utf8'));
  assert.match(html, /<ol><li><b>[^:]+ 접속<\/b>: 화면 열기<\/li><li><b>검색<\/b>: 조건: 이름<\/li><li>https:\/\/example\.com 다운로드<\/li><\/ol>/);
  assert.match(md, /\n {2}2\. \*\*검색\*\*: 조건: 이름\n/);
  for (const [i, file] of built.outputs.entries()) {
    const doc = parseDocument(file, [html, md][i]);
    assert.ok(doc.strongs.some((s) => s.text === '검색' && s.context === 'label'));
    const { diagnostics } = await runChecks({ kind: doc.kind, file, doc }, 'static');
    assert.deepEqual(diagnostics.filter((d) => /^(STRUCT|DESIGN)-/.test(d.ruleId)), []);
  }
});

test('only a bold text that opens an item and precedes a colon counts as a label', () => {
  const strongs = (body) => parseDocument('x.html', `<!DOCTYPE html><html><body><main>${body}</main></body></html>`).strongs.map((s) => s.context);
  assert.deepEqual(strongs('<ul><li><b>라벨</b>: 내용</li></ul>'), ['label']);
  assert.deepEqual(strongs('<ul><li>앞 <b>강조</b>: 내용</li><li><b>강조</b> 내용</li><li><strong>강조</strong>: 내용</li></ul>'), ['body', 'body', 'body']);
});

test('hideTitle drops a table caption and nothing else', () => {
  const report = fixture('perf');
  const shown = renderHtml(report, profile);
  report.tables[0].hideTitle = true;
  const hidden = renderHtml(report, profile);
  assert.match(shown, /<caption>/);
  assert.equal(hidden, shown.replace(/<caption>.*?<\/caption>/, ''));
});

test('a STRUCT-009 directive drops action rows only for the named action', async () => {
  const report = bothFormats(fixture('perf'));
  const placed = report.sections.flatMap((s) => s.subsections).find((sub) => sub.actionRef !== undefined).actionRef;
  const action = report.actions.find((a) => a.id === placed);
  report.recommendationRefs = [];
  delete action.effect;
  delete action.status;
  const refused = await buildReport(workspace(report));
  assert.ok(refused.diagnostics.some((d) => d.ruleId === 'STRUCT-009'));
  report.directives.push({ id: 'd-rows', instruction: '예상 효과와 현황을 빼라', kind: 'preserve', rules: ['STRUCT-009'], refs: [placed] });
  const built = await buildReport(workspace(report));
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
});

test('diagramsFirst puts the diagram right under the subsection title in both formats', async () => {
  const report = bothFormats(fixture('flow'));
  const sub = report.sections.flatMap((s) => s.subsections).find((s) => s.diagramRefs?.length);
  sub.diagramsFirst = true;
  const built = await buildReport(workspace(report));
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
  const [html, md] = built.outputs.map((file) => readFileSync(file, 'utf8'));
  assert.match(html, /<\/h3>\n<figure/);
  assert.match(md, /\n### [^\n]+\n\n```mermaid\n/);
});

test('an empty summary is refused unless a STRUCT-003 directive records the request', async () => {
  const report = bothFormats(fixture('perf'));
  report.summaryRefs = [];
  const refused = await buildReport(workspace(report));
  assert.ok(refused.diagnostics.some((d) => d.ruleId === 'STRUCT-003'));
  report.directives.push({ id: 'd-summary', instruction: '요약 절을 없애라', kind: 'preserve', rules: ['STRUCT-003'], refs: [report.sections[0].id] });
  const built = await buildReport(workspace(report));
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
  for (const file of built.outputs) assert.doesNotMatch(readFileSync(file, 'utf8'), /(<h3>|### )요약/);
});

test('a trailing command is a code block, a strong name is bold and the action chip can follow the items', async () => {
  const report = bothFormats(fixture('perf'));
  report.entities.push({ id: 'cmd', text: 'Get-Service app-*', kind: 'command' }, { id: 'adm', text: '관리자 권한', kind: 'name', strong: true });
  const finding = report.findings.find((f) => f.actionRefs.length);
  const home = report.sections.flatMap((s) => s.subsections).find((s) => s.actionRef === finding.actionRefs[0]);
  if (home.findingRefs.includes(finding.id)) {
    home.findingRefs = home.findingRefs.filter((id) => id !== finding.id);
    report.sections[0].subsections.push({ id: 'sub-steps', title: '실행 순서', findingRefs: [finding.id] });
  }
  finding.items = ['1. {e:adm} 창에서 상태 확인 {e:cmd}', '2. {e:cmd} 결과가 비면 아래 링크 참고'];
  finding.actionAfterItems = true;
  const built = await buildReport(workspace(report));
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
  const [html, md] = built.outputs.map((file) => readFileSync(file, 'utf8'));
  assert.match(html, /<li><b>관리자 권한<\/b> 창에서 상태 확인<pre><code>Get-Service app-\*<\/code><\/pre><\/li>/);
  assert.match(html, /<li><code>Get-Service app-\*<\/code> 결과가 비면 아래 링크 참고<br><span class="jump">/);
  assert.match(md, /1\. \*\*관리자 권한\*\* 창에서 상태 확인\n\n {5}```\n {5}Get-Service app-\*\n {5}```/);
  assert.match(md, /2\. `Get-Service app-\*` 결과가 비면 아래 링크 참고 → 대응: \[/);
});

test('hideSources leaves the sources section out of both formats', async () => {
  const report = bothFormats(fixture('perf'));
  report.document.hideSources = true;
  const built = await buildReport(workspace(report));
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
  for (const file of built.outputs) assert.doesNotMatch(readFileSync(file, 'utf8'), /\d+\\?\. 출처/);
});

test('the same action status and distinct code references are not duplicate claims', async () => {
  const report = bothFormats(fixture('perf'));
  report.actions[1].status = report.actions[0].status;
  report.entities.push({ id: 'ent-next', text: 'settle-step-store', kind: 'identifier' });
  report.sections[0].subsections[0].paragraphs = [['{e:ent-step} 담당자 확인', '{e:ent-next} 담당자 확인']];
  const result = await buildReport(workspace(report));
  assert.equal(result.status, 'ok', JSON.stringify(result.diagnostics));
  report.sections[0].subsections[0].paragraphs[0][1] = '{e:ent-step} 담당자 확인';
  const duplicate = await buildReport(workspace(report));
  assert.ok(duplicate.diagnostics.some(d => d.ruleId === 'PROSE-008'));
});

test('rendered tables follow their own schema even with identical or escaped headers and a chart between them', async () => {
  const report = bothFormats(fixture('perf'));
  const first = report.tables[0];
  first.columns[0].label = '대상_이름';
  report.entities.push({ id: 'ent-long', text: '옛 처리 시간 기준을 관리하는 정산 업무 담당 부서', kind: 'name' });
  first.rows[0].cells[0] = '{e:ent-long}';
  const second = structuredClone(first);
  second.id = 't-extra';
  second.columns[0].kind = 'text';
  second.rows[0].cells[0] = '실행 중간에 다음 처리를 먼저 시작해도 되는지 확인';
  report.tables.unshift(second);
  report.sections[0].subsections[1].tableRefs = [second.id];
  const result = await buildReport(workspace(report));
  assert.equal(result.status, 'ok', JSON.stringify(result.diagnostics));
});

test('a command containing a pipe or a backtick survives a Markdown table', async () => {
  const report = bothFormats(fixture('perf'));
  const command = "printf 'sample' | grep `target`";
  report.entities.push({ id: 'ent-cli', text: command, kind: 'command' });
  report.tables[0].rows[0].cells[0] = '{e:ent-cli}';
  const built = await buildReport(workspace(report));
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
  const markdown = readFileSync(built.outputs[1], 'utf8');
  assert.ok(markdown.includes(command.replace('|', '\\|')));
});

test('a multiline quote keeps blank lines without creating a new Markdown item or heading', async () => {
  const report = bothFormats(fixture('perf'));
  const source = '여기까지입니다.\n\n- 변경·취소 바랍니다.\n## 안내';
  report.quotes.push({ id: 'q-note', sourceRef: 'src-runlog', text: source });
  report.findings[0].items = ['문의 원문 {q:q-note}'];
  report.actions[0].do = '문의 원문 {q:q-note} 공유';
  const built = await buildReport(workspace(report));
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
  const [html, md] = built.outputs.map(file => readFileSync(file, 'utf8'));
  assert.ok(html.includes('<q>' + source + '</q>'));
  assert.ok(md.includes('“여기까지입니다.<br><br>- 변경·취소 바랍니다.<br>\\#\\# 안내”'));
  assert.ok(!md.includes('\n- 변경'));
});
