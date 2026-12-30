import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { proseRules } from '../load.mjs';

const script = fileURLToPath(new URL('../check.mjs', import.meta.url));
const run = (input, ...flags) => spawnSync(process.execPath, [script, ...flags, '-'], { input, encoding: 'utf8' });
const ids = (result) => result.stdout.match(/^PROSE-\d+/gm) ?? [];

for (const rule of proseRules()) {
  test(`${rule.id} examples`, () => {
    const flags = rule.scope === 'outline' ? ['--outline'] : [];
    const bad = run(rule.bad, ...flags);
    assert.equal(bad.status, 1);
    assert.ok(ids(bad).includes(rule.id), bad.stdout);
    const good = run(rule.good, ...flags);
    assert.equal(good.status, 0, good.stdout);
  });
}

test('outline rules run only with --outline', () => {
  const text = '조회·집계 시간이 줄었습니다.';
  assert.equal(run(text).status, 0);
  assert.deepEqual(ids(run(text, '--outline')), ['PROSE-001', 'PROSE-009']);
});

test('polite endings do not hide a vague review sentence', () => {
  assert.deepEqual(ids(run('적용 방식은 추가 검토 필요합니다.')), ['PROSE-004']);
});

test('code, quotes, links and blockquotes are skipped and line numbers are kept', () => {
  const text = ['```', '요약하면', '```', '`요약하면` 호출', '> 요약하면', '"요약하면"이라는 문구 삭제', '- 요약하면 배포가 늦어집니다.'].join('\n');
  const result = run(text);
  assert.deepEqual(ids(result), ['PROSE-008']);
  assert.match(result.stdout, /^PROSE-008 -:7 /);
});

test('a repeated sentence is reported once with the first line', () => {
  const result = run('금요일에 배포가 끝납니다.\n\n금요일에 배포가 끝납니다.');
  assert.deepEqual(ids(result), ['PROSE-008']);
  assert.match(result.stdout, /-:3 1번째 줄/);
});

test('lines without letters or digits outside code are not repeated sentences', () => {
  const text = [
    '| 브랜치 | 배포 그룹 |',
    '| --- | --- |',
    '| `develop` | `sollink-develop` |',
    '| `staging` | `sollink-staging` |',
    '',
    '| 이름 | 값 |',
    '|:---|---:|',
    '|:---|---:|',
    '| --- | --- |',
    '',
    '---',
    '***',
    '---',
    '***',
  ].join('\n');
  const result = run(text);
  assert.equal(result.status, 0, result.stdout);
});

test('repeated prose inside table rows is still reported', () => {
  const text = ['| 항목 | 설명 |', '| --- | --- |', '| `a` | 금요일에 배포가 끝납니다 |', '| `a` | 금요일에 배포가 끝납니다 |'].join('\n');
  const result = run(text);
  assert.deepEqual(ids(result), ['PROSE-008']);
  assert.match(result.stdout, /-:4 3번째 줄/);
});

test('hit lines carry the match and each hit rule purpose follows once', () => {
  const rules = new Map(proseRules().map((rule) => [rule.id, rule.purpose]));
  const text = ['요약하면 배포가 늦어집니다.', '요약하면 일정이 바뀝니다.', '요약하면 범위가 줄었습니다.', '적용 방식은 추가 검토 필요.', '금요일에 배포가 끝납니다.', '금요일에 배포가 끝납니다.'].join('\n');
  const result = run(text);
  assert.equal(result.status, 1);
  assert.deepEqual(result.stdout.trimEnd().split('\n'), [
    'PROSE-008 -:1 "요약하면"',
    'PROSE-008 -:2 "요약하면"',
    'PROSE-008 -:3 "요약하면"',
    'PROSE-004 -:4 "검토 필요"',
    'PROSE-008 -:6 5번째 줄과 같은 문장',
    `  PROSE-008 ${rules.get('PROSE-008')}`,
    `  PROSE-004 ${rules.get('PROSE-004')}`,
    'check: FOUND 5',
  ]);
});

test('--rules lists the active rules and bad usage exits 2', () => {
  const list = (...flags) => spawnSync(process.execPath, [script, '--rules', ...flags], { encoding: 'utf8' });
  assert.equal(ids(list()).length, 6);
  assert.equal(ids(list('--outline')).length, 10);
  assert.equal(spawnSync(process.execPath, [script]).status, 2);
  assert.equal(spawnSync(process.execPath, [script, '/nonexistent/file.md']).status, 2);
});

test('different masked references of equal length are not the same sentence', () => {
  const lines = [
    '담당자에게 https://example.org/a 전달을 요청합니다.',
    '담당자에게 https://example.org/b 전달을 요청합니다.',
    '담당자에게 "신청" 전달을 요청합니다.',
    '담당자에게 "삭제" 전달을 요청합니다.',
  ];
  const check = run(lines.join('\n'));
  assert.equal(check.status, 0, check.stdout);
  const repeated = run([...lines, lines[0]].join('\n'));
  assert.match(repeated.stdout, /PROSE-008 -:5 1번째 줄/);
});
