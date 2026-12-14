import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const script = join(root, 'tools/token-audit/bench.mjs');

function release(crate) {
  const build = spawnSync('cargo', ['build', '--release', '--locked', '--manifest-path', join(root, crate, 'Cargo.toml')], { encoding: 'utf8' });
  assert.equal(build.status, 0, build.stderr);
  return join(root, crate, 'target/release', crate);
}

test('bench measures every scenario of the five skills for both trees offline', { timeout: 1_500_000 }, () => {
  const handover = release('couch-handover');
  const toss = release('couch-toss');
  const args = ['--base', root, '--head', root, '--handover-base', handover, '--handover-head', handover, '--toss-base', toss, '--toss-head', toss, '--json'];
  const run = spawnSync(process.execPath, [script, ...args], { encoding: 'utf8', maxBuffer: 1 << 26 });
  assert.equal(run.status, 0, run.stderr);
  const rows = JSON.parse(run.stdout);

  const expected = {
    'couch-report': ['fix-loop-30', 'fix-loop-150', 'render-text'],
    'couch-prose': ['rules', 'check-0', 'check-5', 'check-40'],
    'couch-review': ['plan-112', 'first-publish'],
    'couch-handover': ['list-200'],
    'couch-toss': ['normal', 'multi-round', 'large', 'repeat', 'failure', 'resume'],
  };
  for (const [skill, scenarios] of Object.entries(expected)) {
    for (const scenario of scenarios) {
      for (const tree of ['base', 'head']) {
        const row = rows.find((candidate) => candidate.skill === skill && candidate.scenario === scenario && candidate.tree === tree);
        assert.ok(row, `${skill} ${scenario} ${tree}`);
        assert.equal(row.skipped, undefined, `${skill} ${scenario}: ${row.skipped}`);
        assert.equal(row.failed, undefined, `${skill} ${scenario}: ${row.failed}`);
        assert.ok(row.derived ? row.bytes > 0 : row.calls >= 1 && row.bytes > 0 && row.lines > 0, JSON.stringify(row));
      }
    }
  }

  for (const row of rows.filter((candidate) => candidate.same !== undefined)) assert.equal(row.same, true, JSON.stringify(row));
  for (const row of rows.filter((candidate) => candidate.skill !== 'couch-toss')) assert.ok(row.result && row.ms >= 0, JSON.stringify(row));

  const tossRows = rows.filter((row) => row.skill === 'couch-toss');
  assert.ok(tossRows.every((row) => row.stubOnly === true && row.childStarts > 0 && row.ledgerReads === 0 && row.read === undefined), JSON.stringify(tossRows));
  const headRow = (scenario) => tossRows.find((row) => row.scenario === scenario && row.tree === 'head');
  for (const scenario of ['normal', 'multi-round', 'large', 'repeat', 'failure']) {
    const row = headRow(scenario);
    assert.ok(row.inBytes > 0 && row.carried > row.bytes && row.dueBytes > 0, JSON.stringify(row));
  }
  assert.deepEqual(['normal', 'multi-round', 'large', 'repeat', 'failure'].map((scenario) => headRow(scenario).result), [
    'COMPLETED rounds 1 resolved 3', 'COMPLETED rounds 3 resolved 3', 'COMPLETED rounds 2 resolved 30', 'COMPLETED rounds 1 resolved 3', 'BLOCKED rounds 1 resolved 0',
  ]);
  assert.equal(headRow('repeat').calls, headRow('normal').calls + 1);
  const resume = headRow('resume');
  assert.ok(resume.derived && resume.dueInPrompt === true && resume.calls === 0 && resume.promptActionBytes > 0, JSON.stringify(resume));
  const normal = headRow('normal');
  assert.ok(normal.childArgs > 0 && normal.childArgBytes > 0 && /not observable offline/.test(normal.childNote));
  assert.ok(!run.stdout.includes(tmpdir()) && !run.stdout.includes(root));
});

test('a handover binary that cannot start is reported as skipped without a path', { timeout: 600_000 }, () => {
  const missing = join(tmpdir(), 'bench-missing-binary-3c7a');
  const run = spawnSync(process.execPath, [script, '--base', root, '--head', root, '--handover-base', missing, '--handover-head', missing, '--json'], { encoding: 'utf8', maxBuffer: 1 << 26 });
  assert.equal(run.status, 0, run.stderr);
  const rows = JSON.parse(run.stdout).filter((row) => row.skill === 'couch-handover');
  assert.equal(rows.length, 2);
  for (const row of rows) {
    assert.equal(row.skipped, 'the couch-handover binary could not be started');
    assert.equal(row.calls, undefined);
  }
  assert.ok(!run.stdout.includes('bench-missing-binary-3c7a'));
});

test('bad options exit 2 with one usage line', () => {
  for (const args of [[], ['--base', root], ['--head', root, '--base'], ['--bogus', 'x', '--base', root, '--head', root], ['--repeat', '0', '--base', root, '--head', root]]) {
    const run = spawnSync(process.execPath, [script, ...args], { encoding: 'utf8' });
    assert.equal(run.status, 2);
    assert.match(run.stderr, /^usage: [^\n]*\n$/);
  }
});

test('a failing run prints a path-free diagnostic', () => {
  const missing = join(tmpdir(), 'bench-missing-tree-9d2e');
  const run = spawnSync(process.execPath, [script, '--base', missing, '--head', missing], { encoding: 'utf8' });
  assert.equal(run.status, 1);
  assert.match(run.stderr, /^bench: run failed \([A-Za-z0-9]+\)\n$/);
  assert.ok(!run.stderr.includes('bench-missing-tree-9d2e') && !run.stderr.includes('bench.mjs'));
});
