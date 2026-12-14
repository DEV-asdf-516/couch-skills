import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { copyFileSync, existsSync, mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const home = mkdtempSync(join(tmpdir(), 'couch-report-home-'));

function workspace(...names) {
  const dir = mkdtempSync(join(tmpdir(), 'couch-report-audit-'));
  for (const name of names) copyFileSync(join(root, 'tests/fixtures/audit', name), join(dir, name));
  return dir;
}

function audit(dir, name, json = false) {
  const run = spawnSync(process.execPath, [join(root, 'scripts/cli.mjs'), 'audit', name, ...(json ? ['--json'] : [])], {
    cwd: dir,
    encoding: 'utf8',
    env: { ...process.env, COUCH_REPORT_HOME: home },
  });
  return { code: run.status, stdout: run.stdout, result: json ? JSON.parse(run.stdout) : null };
}

const locate = (text, marker, offset = 0) => {
  const lines = text.split('\n');
  const index = lines.findIndex((line) => line.includes(marker));
  assert.ok(index >= 0, marker);
  return { line: index + 1, column: lines[index].indexOf(marker) + 1 + offset };
};

for (const [name, markers] of [
  ['defects.md', { action: '* **조치**', recommendation: '1. 검토 위임' }],
  ['defects.html', { action: '<dl>', recommendation: '<li>검토 위임' }],
]) {
  test(`audit ${name} reports each defect at its original position`, () => {
    const dir = workspace(name);
    const text = readFileSync(join(dir, name), 'utf8');
    const { result } = audit(dir, name, true);
    const has = (ruleId, where) => result.diagnostics.some((d) => d.ruleId === ruleId && d.line === where.line && (where.column === undefined || d.column === where.column));
    const expected = [
      ['PROSE-001', locate(text, '&#45768;')],
      ['PROSE-001', locate(text, '<b>니다', '<b>'.length)],
      ['STRUCT-008', { line: locate(text, markers.recommendation).line }],
      ['STRUCT-006', { line: locate(text, '승인 대기 문서가 쌓인 상태').line }],
      ['STRUCT-012', { line: locate(text, '승인 대기 증가. 반려').line }],
      ['STRUCT-007', { line: locate(text, '반려 문서 재상신 지연').line }],
      ['STRUCT-009', { line: locate(text, markers.action).line }],
      ['STRUCT-004', { line: locate(text, '1-3. 반려 처리').line }],
      ['STRUCT-005', { line: locate(text, '압도적인 개선 효과').line }],
    ];
    for (const [ruleId, where] of expected) assert.ok(has(ruleId, where), `${ruleId} at ${JSON.stringify(where)}\n${JSON.stringify(result.diagnostics)}`);
    const boundaries = result.diagnostics.filter((d) => d.ruleId === 'STRUCT-012');
    assert.deepEqual(boundaries.map((d) => d.line), [locate(text, '승인 대기 증가. 반려').line]);
    assert.notEqual(result.status, 'ok');
  });
}

test('a conforming Markdown report passes and the same HTML never prints a design pass', () => {
  const dir = workspace('good.md', 'good.html');
  const markdown = audit(dir, 'good.md');
  assert.equal(markdown.code, 0);
  assert.equal(markdown.stdout, 'audit: ok directives=0\n');
  const html = audit(dir, 'good.html', true);
  assert.equal(html.code, 2);
  assert.ok(html.result.diagnostics.every((d) => d.ruleId === 'INPUT' && d.severity === 'warning'), JSON.stringify(html.result.diagnostics));
  assert.equal(html.result.states.renderCheck, 'INCOMPLETE');
});

test('audit leaves files untouched, runs no script and lists out-of-scope parts', () => {
  const dir = workspace('scripted.html', 'good.md');
  const before = ['scripted.html', 'good.md'].map((name) => readFileSync(join(dir, name)));
  const html = audit(dir, 'scripted.html');
  audit(dir, 'good.md');
  assert.deepEqual(['scripted.html', 'good.md'].map((name) => readFileSync(join(dir, name))), before);
  assert.equal(existsSync(join(dir, 'audit-marker.txt')), false);
  assert.match(html.stdout, /^file \S*scripted\.html$/m);
  assert.match(html.stdout, /^DESIGN-010 4:1 external stylesheet https:\/\/cdn\.example\.test\/theme\.css/m);
  assert.match(html.stdout, /^DESIGN-010 5:1 script/m);
  assert.doesNotMatch(html.stdout, /: ok/);
  assert.equal(html.code, 2);
});

test('decoration is found by structure, not by class name', () => {
  const dir = mkdtempSync(join(tmpdir(), 'couch-report-audit-'));
  const html = `<!doctype html><html><head><style>
.metric-x { border: 1px solid #d9d9d9; font-size: 32px; }
.note-y { background: #f2f6ff; }
.row-z { border-left: 4px solid #2266cc; }
.fx-w { background-image: var(--g); }
:root { --g: linear-gradient(#ffffff, #eeeeee); }
.p-v::before { content: "NEW"; }
</style></head><body>
<p class="tag-u">신규</p>
<h1>처리 성능 점검</h1>
<div class="metric-x">240ms</div>
</body></html>\n`;
  writeFileSync(join(dir, 'deco.html'), html);
  const { result } = audit(dir, 'deco.html', true);
  const rules = (id) => result.diagnostics.filter((d) => d.ruleId === id).map((d) => d.line);
  assert.deepEqual(rules('DESIGN-008').sort((a, b) => a - b), [3, 4, 7, 9, 11]);
  assert.deepEqual(rules('DESIGN-009').sort((a, b) => a - b), [5, 6]);
});
