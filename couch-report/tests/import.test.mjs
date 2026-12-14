import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { copyFileSync, mkdtempSync, readFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { parseDocument } from '../scripts/lib/document.mjs';
import { importDocument } from '../scripts/lib/import.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
const fixture = (name) => join(root, 'tests/fixtures/audit', name);

test('init --from writes metric stubs with raw text and locators plus positioned diagnostics', () => {
  const dir = mkdtempSync(join(tmpdir(), 'couch-report-import-'));
  const source = join(dir, 'good.md');
  copyFileSync(fixture('good.md'), source);
  const run = spawnSync(process.execPath, [join(root, 'scripts/cli.mjs'), 'init', join(dir, 'ws'), '--from', source], {
    encoding: 'utf8',
    env: { ...process.env, COUCH_REPORT_HOME: mkdtempSync(join(tmpdir(), 'couch-report-home-')) },
  });
  assert.equal(run.status, 2);
  assert.match(run.stdout, /^file \S+good\.md$/m);
  assert.match(run.stdout, /^INPUT 7:1 summary item/m);
  assert.match(run.stdout, /^INPUT 11:1 recommendation item/m);
  const report = JSON.parse(readFileSync(join(dir, 'ws', 'report.json'), 'utf8'));
  assert.equal(report.document.name, '정산 배치 처리 성능 분석');
  assert.deepEqual(report.document.meta, [{ label: '기간', value: '2026-09 ~ 2026-10' }, { label: '대상', value: '가상 정산 배치' }]);
  assert.equal(report.sources[0].sha256, createHash('sha256').update(readFileSync(source)).digest('hex'));
  assert.deepEqual(
    report.metrics.map((m) => [m.raw, m.locator, m.sourceRef, m.value]),
    [['240ms', 'L20', 'src-import', ''], ['180ms', 'L20', 'src-import', ''], ['240ms', 'L24', 'src-import', ''], ['180ms', 'L25', 'src-import', '']],
  );
  assert.equal(report.findings[0].claim, '정산 배치 평균 처리 시간 {m:m-1}에서 {m:m-2}로 감소');
  assert.equal(report.findings[0].certainty, 'unverified');
  assert.deepEqual(report.findings[0].actionRefs, ['a-1']);
  assert.equal(report.actions[0].do, '조회 결과 캐시 적용');
  assert.deepEqual(report.actions[0].conditions, ['캐시 만료 주기는 정산 주기와 동일']);
  assert.deepEqual(report.tables[0].rows[0].cells, ['이전 기간', '{m:m-3}']);
});

test('importDocument maps an HTML definition list to an action and reports unmapped paragraphs', () => {
  const path = fixture('defects.html');
  const { report, diagnostics } = importDocument(parseDocument(path, readFileSync(path, 'utf8')), path);
  assert.equal(report.actions[0].do, '검토 위임 기준 지정');
  assert.equal(report.actions[0].status, '기준 초안 없음');
  assert.ok(report.metrics.some((m) => m.raw === '3.5일'));
  assert.equal(report.findings[0].claim, '승인 대기 문서가 쌓인 상태');
  assert.deepEqual(report.sections[0].subsections[0].findingRefs.slice(0, 1), [report.findings[0].id]);
  assert.ok(!diagnostics.some((d) => d.message.startsWith('paragraph')));
});

test('importDocument drafts findings from paragraphs and nested lists in a document without H3 headings', () => {
  const path = 'plain.md';
  const source = [
    '# 처리 흐름 정리',
    '',
    '범위: 예시 시스템',
    '',
    '처리 흐름은 세 단계로 나뉜다. 단계마다 담당 작업이 다르다.',
    '',
    '## 수집 단계',
    '',
    '- 수집 작업이 들어오는 항목을 받는다',
    '  - 첫째 항목',
    '  - 둘째 항목',
    '',
    '## 정리 단계',
    '',
    '정리 작업이 하루 {m:x} 번 돈다.',
    '',
  ].join('\n');
  const { report, diagnostics } = importDocument(parseDocument(path, source), path);
  assert.deepEqual(
    report.sections.map((s) => [s.title, s.subsections.map((sub) => [sub.title, sub.findingRefs.length])]),
    [['개요', [['개요', 2]]], ['수집 단계', [['수집 단계', 1]]], ['정리 단계', [['정리 단계', 1]]]],
  );
  assert.deepEqual(report.findings.slice(0, 2).map((f) => f.claim), ['처리 흐름은 세 단계로 나뉜다.', '단계마다 담당 작업이 다르다.']);
  assert.deepEqual(report.findings[2].items, ['첫째 항목', '둘째 항목']);
  assert.ok(report.findings.every((f) => f.certainty === 'unverified' && f.actionRefs.length === 0));
  assert.equal(diagnostics.filter((d) => d.message.startsWith('content without an H3')).length, 3);
  assert.ok(!diagnostics.some((d) => /^(paragraph|list block|nested)/.test(d.message)));
});
