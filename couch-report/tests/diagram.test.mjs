import assert from 'node:assert/strict';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { diagramFit, flowLayout, flowMermaid } from '../scripts/lib/diagram.mjs';
import { parseDocument } from '../scripts/lib/document.mjs';
import { buildReport, lintReport } from '../scripts/lib/pipeline.mjs';
import { runChecks } from '../scripts/lib/rules.mjs';
import { freeze } from '../scripts/lib/workspace.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
process.env.COUCH_REPORT_HOME = mkdtempSync(join(tmpdir(), 'couch-report-home-'));
const fixture = () => JSON.parse(readFileSync(join(root, 'tests/fixtures/flow.json'), 'utf8'));
const profile = JSON.parse(readFileSync(join(root, 'rules/profiles/default.json'), 'utf8'));

function workspace(report) {
  const path = join(mkdtempSync(join(tmpdir(), 'couch-report-diagram-')), 'report.json');
  writeFileSync(path, JSON.stringify(report, null, 2));
  assert.equal(freeze(path).status, 'ok');
  return path;
}

const lintIds = async (report) => (await lintReport(workspace(report))).diagnostics;

test('a flow diagram renders as wide and narrow SVGs plus a mermaid block, and items as a nested list', async () => {
  const report = fixture();
  assert.equal(report.actions[0].conditions, undefined);
  const built = await buildReport(workspace(report));
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
  const [html, md] = built.outputs.map((file) => readFileSync(file, 'utf8'));

  assert.equal(html.match(/<svg role="img" data-kind="flow" class="flow-(wide|narrow)"/g).length, 2);
  assert.equal(html.match(/<polygon /g).length, 2 * report.diagrams[0].edges.length);
  assert.match(html, /<figure><figcaption>데이터 처리 흐름<\/figcaption>/);
  assert.match(html, /재처리 실행 제외<ul><li>제공처 A<\/li><li>제공처 B<\/li><li>제공처 C<\/li><\/ul><\/li>/);
  assert.doesNotMatch(html, /산정 조건/);

  assert.match(md, /```mermaid\n---\ntitle: "데이터 처리 흐름"\n---\nflowchart LR\n {2}n1\["요청 접수 작업"\]/);
  assert.match(md, /\n {2}n4 --> n5\n```/);
  assert.match(md, /재처리 실행 제외\n {2}- 제공처 A\n {2}- 제공처 B\n {2}- 제공처 C\n/);

  for (const [i, file] of built.outputs.entries()) {
    const doc = parseDocument(file, [html, md][i]);
    const roles = doc.sentences.filter((s) => /^제공처/.test(s.text)).map((s) => [s.role, s.field]);
    assert.deepEqual(roles, [['item', 'items'], ['item', 'items'], ['item', 'items']]);
    assert.ok(doc.sentences.some((s) => s.role === 'condition' && s.text === '재처리 실행 제외'));
    const { diagnostics } = await runChecks({ kind: doc.kind, file, doc }, 'static');
    assert.deepEqual(diagnostics.filter((d) => /^(STRUCT|DESIGN|CHART)-/.test(d.ruleId)), []);
  }
});

test('broken diagram graphs fail STRUCT-013', async () => {
  const cases = {
    'missing node': (d) => d.edges.push({ from: 'n-reader', to: 'n-none' }),
    'isolated node': (d) => d.nodes.push({ id: 'n-alone', entityRef: 'ent-reader' }),
    cycle: (d) => d.edges.push({ from: 'n-reader', to: 'n-api' }),
    'self loop': (d) => d.edges.push({ from: 'n-store', to: 'n-store' }),
    'duplicate edge': (d) => d.edges.push({ from: 'n-store', to: 'n-reader' }),
    'unknown entity': (d) => (d.nodes[0].entityRef = 'ent-none'),
  };
  for (const [name, mutate] of Object.entries(cases)) {
    const report = fixture();
    mutate(report.diagrams[0]);
    const diagnostics = await lintIds(report);
    assert.ok(diagnostics.some((d) => d.ruleId === 'STRUCT-013' && d.astPath.startsWith('/diagrams/0')), `${name}: ${JSON.stringify(diagnostics)}`);
  }
  const dangling = fixture();
  dangling.sections[0].subsections[0].diagramRefs = ['d-none'];
  assert.ok((await lintIds(dangling)).some((d) => d.ruleId === 'STRUCT-013' && /dangling reference d-none/.test(d.message)));
});

test('diagrams that cannot be laid out fail CHART-008', async () => {
  const many = fixture();
  for (let i = 0; i < 8; i++) {
    many.diagrams[0].nodes.push({ id: `n-extra-${i}`, entityRef: 'ent-reader' });
    many.diagrams[0].edges.push({ from: 'n-reader', to: `n-extra-${i}` });
  }
  const long = fixture();
  long.entities.find((e) => e.id === 'ent-store').text = '여러 작업이 남긴 기록을 한곳에 모아 오래 보관하고 다시 나눠 주는 공용 저장소';
  const crossing = fixture();
  crossing.diagrams[0].edges.push({ from: 'n-file', to: 'n-reader' });
  for (const [name, report, pattern] of [
    ['too many nodes', many, /13 nodes, above 12/],
    ['long name', long, /does not fit in 3 lines/],
    ['crossing edge', crossing, /crosses node n-store/],
  ]) {
    const diagnostics = await lintIds(report);
    assert.ok(diagnostics.some((d) => d.ruleId === 'CHART-008' && pattern.test(d.message)), `${name}: ${JSON.stringify(diagnostics)}`);
  }
});

test('the HTML check accepts labelled flow nodes and rejects unlabelled ones', async () => {
  const report = fixture();
  const built = await buildReport(workspace(report));
  const html = readFileSync(built.outputs[0], 'utf8');
  const check = async (source) => {
    const doc = parseDocument('flow.html', source);
    return (await runChecks({ kind: doc.kind, file: 'flow.html', doc }, 'static')).diagnostics.map((d) => d.ruleId);
  };
  assert.ok(!(await check(html)).includes('CHART-001'));
  assert.ok((await check(html.replace(/<text [^>]*>(<tspan[^>]*>[^<]*<\/tspan>)+<\/text>/, ''))).includes('CHART-001'));
});

test('inline code may carry only the theme code background', async () => {
  const check = async (css) => {
    const doc = parseDocument('code.html', `<!doctype html><html lang="ko"><head><style>${css}</style></head><body><h1>제목</h1><p><code>job_id</code></p></body></html>`);
    return (await runChecks({ kind: doc.kind, file: 'code.html', doc }, 'static')).diagnostics.filter((d) => d.ruleId === 'DESIGN-008');
  };
  assert.deepEqual(await check('code { background: #f2f2f2; }'), []);
  assert.equal((await check('code { background: #ffe08a; }')).length, 1);
  assert.equal((await check('p { background: #f2f2f2; }')).length, 1);
});

test('a number in a flow diagram title passes lint, build and export alike', async () => {
  const report = fixture();
  report.diagrams[0].title = '2단계 처리 흐름';
  const path = workspace(report);
  assert.deepEqual((await lintReport(path)).diagnostics.filter((d) => d.ruleId === 'CHART-002'), []);
  const built = await buildReport(path);
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
});

test('a blank node name fails CHART-008 and never yields a non-finite layout', () => {
  const report = fixture();
  report.entities.find((e) => e.id === 'ent-store').text = '   ';
  assert.ok(diagramFit(report, profile).some((d) => /blank name/.test(d.message)));
  for (const direction of ['wide', 'narrow']) {
    const layout = flowLayout(report.diagrams[0], report, profile.tokens, direction);
    const numbers = [...layout.boxes.values()].flatMap((b) => [b.x, b.y, b.w, b.h]).concat(layout.edges.flatMap((e) => [...e.line, ...e.head.flat()]));
    assert.ok(numbers.every(Number.isFinite), direction);
  }
});

test('an edge that passes through a node between sample points still fails CHART-008', () => {
  const report = fixture();
  report.entities.push({ id: 'ent-step', text: '작업', kind: 'name', sourceRef: 'src-design' });
  const pairs = [[3, 6], [5, 6], [1, 3], [0, 4], [0, 3], [0, 5], [2, 6]];
  report.diagrams = [{
    id: 'd-flow',
    title: '처리 흐름',
    nodes: Array.from({ length: 7 }, (_, i) => ({ id: `n${i}`, entityRef: 'ent-step' })),
    edges: pairs.map(([a, b]) => ({ from: `n${a}`, to: `n${b}` })),
  }];
  assert.ok(diagramFit(report, profile).some((d) => /crosses node/.test(d.message)));
});

test('the mermaid block keeps line breaks, fences and quotes in names out of its syntax', () => {
  const report = fixture();
  report.diagrams[0].title = '흐름\n```\n# 다음 장';
  report.entities.find((e) => e.id === 'ent-store').text = '공용 "저장소"\n```';
  const md = flowMermaid(report.diagrams[0], report);
  const lines = md.split('\n');
  assert.equal(lines.filter((line) => line.startsWith('```')).length, 2);
  assert.equal(lines.at(-1), '```');
  assert.ok(lines.includes('title: "흐름 ``` # 다음 장"'));
  assert.ok(lines.some((line) => line.endsWith('["공용 #quot;저장소#quot; #96;#96;#96;"]')));
});

test('hideTitle drops the visible diagram title but keeps the accessible name', async () => {
  const report = fixture();
  report.diagrams[0].hideTitle = true;
  const built = await buildReport(workspace(report));
  assert.equal(built.status, 'ok', JSON.stringify(built.diagnostics));
  const [html, md] = built.outputs.map((file) => readFileSync(file, 'utf8'));
  assert.doesNotMatch(html, /<figcaption>데이터 처리 흐름/);
  assert.match(html, /<title>데이터 처리 흐름<\/title>/);
  assert.match(md, /```mermaid\nflowchart LR\n/);
});
