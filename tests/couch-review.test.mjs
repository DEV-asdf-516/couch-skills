import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { appendFileSync, cpSync, mkdtempSync, rmSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { test } from 'node:test';

const root = fileURLToPath(new URL('..', import.meta.url));

function setup(t) {
  const work = mkdtempSync(join(tmpdir(), 'couch-review-'));
  t.after(() => rmSync(work, { recursive: true, force: true }));
  for (const name of ['couch-review', 'couch-comments']) cpSync(join(root, name), join(work, name), { recursive: true });
  const repo = join(work, 'repo');
  execFileSync('git', ['init', '-q', repo]);
  execFileSync('git', ['-c', 'user.name=test', '-c', 'user.email=test@example.com', '-c', 'commit.gpgsign=false', 'commit', '-q', '--allow-empty', '-m', 'init'], { cwd: repo });
  writeFileSync(join(repo, 'note.txt'), 'first\n');
  const sync = (command) => execFileSync('node', [join(work, 'couch-review/scripts/sync.mjs'), repo, command], { encoding: 'utf8' });
  return { work, repo, sync };
}

test('an unchanged page is neither planned nor published again', (t) => {
  const { sync } = setup(t);
  assert.match(sync('build'), /publish_files/);
  assert.match(sync('plan'), /^nothing to do/);
  assert.match(sync('build'), /publish: skip/);
});

for (const path of [
  'couch-review/scripts/template.html', 'couch-review/scripts/ui/review.css', 'couch-review/scripts/ui/search.js',
  'couch-comments/comments.css', 'couch-comments/comments.js', 'couch-comments/replies.js',
]) {
  test(`a change in ${path} alone rebuilds the page`, (t) => {
    const { work, sync } = setup(t);
    sync('build');
    appendFileSync(join(work, path), '\n');
    assert.match(sync('plan'), /^page UI changed/);
    assert.match(sync('build'), /publish_files/);
    assert.match(sync('plan'), /^nothing to do/);
  });
}

test('a changed repository file is still planned as a file change', (t) => {
  const { repo, sync } = setup(t);
  sync('build');
  writeFileSync(join(repo, 'note.txt'), 'second\n');
  assert.match(sync('plan'), /^changed 1: note\.txt/);
});

test('a long changed list is cut at 20 names while db_query covers every path', (t) => {
  const { repo, sync } = setup(t);
  const names = Array.from({ length: 25 }, (_, i) => `file-${String(i).padStart(2, '0')}.txt`);
  for (const name of names) writeFileSync(join(repo, name), 'first\n');
  sync('build');
  for (const name of names) writeFileSync(join(repo, name), 'second\n');
  const lines = sync('plan').trimEnd().split('\n');
  assert.equal(lines[0], `changed 25: ${names.slice(0, 20).join(', ')} (+5 more)`);
  const queried = lines
    .filter((line) => line.startsWith('db_query comments where: '))
    .flatMap((line) => JSON.parse(line.slice('db_query comments where: '.length))[0].value);
  assert.deepEqual(queried.sort(), names);
});

test('a repository without couch-review state is told to build, not to remap', (t) => {
  const { sync } = setup(t);
  const output = sync('plan');
  assert.match(output, /^no last-build\.json: first build, run build/);
  assert.doesNotMatch(output, /db_list|then remap/);
});
