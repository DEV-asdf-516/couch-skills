import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdtempSync, readFileSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';
import { fixFile } from '../scripts/lib/pipeline.mjs';
import { freeze } from '../scripts/lib/workspace.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
process.env.COUCH_REPORT_HOME = mkdtempSync(join(tmpdir(), 'couch-report-home-'));
const fixture = () => JSON.parse(readFileSync(join(root, 'tests/fixtures/perf.json'), 'utf8'));

function workspace(frozen, edit) {
  const path = join(mkdtempSync(join(tmpdir(), 'couch-report-ws-')), 'report.json');
  writeFileSync(path, JSON.stringify(frozen, null, 2));
  assert.equal(freeze(path).status, 'ok');
  edit(frozen);
  writeFileSync(path, JSON.stringify(frozen, null, 2));
  return path;
}
const read = (path) => JSON.parse(readFileSync(path, 'utf8'));

test('fix applies only safe edits and a second run changes no byte', async () => {
  const path = workspace(fixture(), (r) => {
    r.actions[0].do = '{ E : ent-step}  조회·집계 결과 캐시 적용 ';
    r.actions[0].conditions = ['캐시 만료 주기는 정산 주기와 동일. 야간 실행 기준'];
    r.sections[0].title = '1. 처리 시간 {#time}';
    r.sections[0].subsections[1].title = '1-2.  단계별 비중';
  });
  const first = await fixFile(path);
  assert.equal(first.status, 'ok', JSON.stringify(first.diagnostics));
  const fixed = read(path);
  assert.equal(fixed.actions[0].do, '{e:ent-step} 조회, 집계 결과 캐시 적용');
  assert.deepEqual(fixed.actions[0].conditions, ['캐시 만료 주기는 정산 주기와 동일.', '야간 실행 기준']);
  assert.equal(fixed.sections[0].title, '처리 시간');
  assert.equal(fixed.sections[0].subsections[1].title, '단계별 비중');
  assert.deepEqual(fixed.findings, fixture().findings);
  const bytes = readFileSync(path);
  const second = await fixFile(path);
  assert.equal(second.status, 'ok');
  assert.deepEqual(readFileSync(path), bytes);
});

test('an edit that would change a number or a protected condition is rolled back with its diagnostic', async () => {
  const path = workspace(fixture(), (r) => {
    r.findings[0].conditions = ['재시도 실행 제외. 야간 실행 기준'];
    r.actions[0].status = '대상 3·1 구간 미적용';
    r.actions[1].do = '{e:ent-step}  단계 구간별 소요 시간 측정';
  });
  const before = read(path);
  const result = await fixFile(path);
  const after = read(path);
  assert.equal(after.actions[0].status, before.actions[0].status);
  assert.deepEqual(after.findings[0].conditions, before.findings[0].conditions);
  assert.equal(after.actions[1].do, '{e:ent-step} 단계 구간별 소요 시간 측정');
  const found = result.diagnostics.map((d) => `${d.ruleId} ${d.astPath}`);
  assert.ok(found.includes('PROSE-009 /actions/0/status'), found.join('\n'));
  assert.ok(found.includes('STRUCT-012 /findings/0/conditions/0'), found.join('\n'));
});

test('strings of a node under a preserve directive stay byte-identical', async () => {
  const path = workspace(fixture(), (r) => {
    r.actions[0].do = '{e:ent-step}   조회 결과 캐시 적용';
    r.actions[0].conditions = ['캐시 만료 주기는 정산 주기와 동일.  야간 실행 기준'];
    r.actions[1].do = '{e:ent-step}  단계 구간별 소요 시간 측정';
    r.directives.push({ id: 'd-keep', instruction: '조치 문구 그대로 유지', kind: 'preserve', rules: ['STRUCT-012'], refs: ['a-cache'] });
  });
  const before = read(path);
  await fixFile(path);
  const after = read(path);
  assert.deepEqual(after.actions[0], before.actions[0]);
  assert.equal(after.actions[1].do, '{e:ent-step} 단계 구간별 소요 시간 측정');
});

test('fix prints its applied and reverted edits before the lint summary and exits like lint', () => {
  const path = workspace(fixture(), (r) => {
    r.findings[0].conditions = ['재시도 실행 제외. 야간 실행 기준'];
    r.actions[0].status = '대상 3·1 구간 미적용';
    r.actions[1].do = '{e:ent-step}  단계 구간별 소요 시간 측정';
  });
  const cli = (...args) => spawnSync(process.execPath, [join(root, 'scripts/cli.mjs'), ...args, path], { encoding: 'utf8' });
  const fix = cli('fix');
  const lines = fix.stdout.trimEnd().split('\n');
  assert.equal(lines.at(-2), 'fix: applied 1 edit(s): /actions/1/do reverted 2');
  assert.equal(lines.at(-1), 'fix: FAIL errors=4 directives=0');
  const lint = cli('lint');
  assert.equal(fix.status, 1);
  assert.equal(lint.status, fix.status);
  assert.deepEqual(lines.slice(0, -2), lint.stdout.trimEnd().split('\n').slice(0, -1));
  const json = JSON.parse(cli('fix', '--json').stdout);
  assert.deepEqual(Object.keys(json), ['command', 'status', 'diagnostics', 'states']);
  assert.equal(json.diagnostics.length, 4);
});
