import assert from 'node:assert/strict';
import { execFileSync } from 'node:child_process';
import { appendFileSync, cpSync, mkdtempSync, readFileSync, rmSync, symlinkSync, writeFileSync } from 'node:fs';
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
  const invoke = (args, input) => execFileSync(process.execPath, [join(work, 'couch-review/scripts/sync.mjs'), repo, ...args], { encoding: 'utf8', input, stdio: 'pipe' });
  const sync = (...args) => invoke(args);
  const state = join(repo, '.git/couch-review');
  const published = () => {
    sync('registered', 'test', 'https://claude.ai/test', 'v1');
    sync('published', 'v2');
  };
  return { work, repo, sync, state, published, invoke };
}

test('an unchanged page is neither planned nor published again', (t) => {
  const { sync, published } = setup(t);
  assert.match(sync('build'), /publish_files/);
  published();
  assert.match(sync('plan'), /^nothing to do/);
  assert.match(sync('build'), /publish: skip/);
});

for (const path of [
  'couch-review/scripts/template.html', 'couch-review/scripts/ui/review.css', 'couch-review/scripts/ui/search.js',
  'couch-review/scripts/ui/viewport.js', 'couch-review/scripts/ui/references.js',
  'couch-comments/comments.css', 'couch-comments/comments.js', 'couch-comments/replies.js',
]) {
  test(`a change in ${path} alone rebuilds the page`, (t) => {
    const { work, sync, published } = setup(t);
    sync('build');
    published();
    appendFileSync(join(work, path), '\n');
    assert.match(sync('plan'), /^page UI changed/);
    assert.match(sync('build'), /publish_files/);
    sync('published', 'v3');
    assert.match(sync('plan'), /^nothing to do/);
  });
}

test('a changed repository file is still planned as a file change', (t) => {
  const { repo, sync, published } = setup(t);
  sync('build');
  published();
  writeFileSync(join(repo, 'note.txt'), 'second\n');
  assert.match(sync('plan'), /^changed 1: note\.txt/);
});

test('a failed upload and an undeclared database remain pending until publication is confirmed', (t) => {
  const { sync, state, repo } = setup(t);
  writeFileSync(join(repo, 'note.txt'), 'const token = "example-placeholder-1234";\n');
  const first = sync('build');
  assert.match(first, /secret candidates: 1 \(new 1\)/);
  assert.doesNotMatch(first + readFileSync(join(state, 'secrets-pending.json')), /example-placeholder/);
  assert.match(sync('plan'), /publish pending/);
  const snapshot = readFileSync(join(state, 'latest-snap.txt'), 'utf8');
  assert.match(sync('build'), /publish_files \(first\)/);
  assert.equal(readFileSync(join(state, 'latest-snap.txt'), 'utf8'), snapshot);
  assert.throws(() => sync('ack'));
  sync('registered', 'test', 'https://claude.ai/test', 'v1');
  assert.match(sync('plan'), /declare_capabilities/);
  assert.match(sync('build'), /declare_capabilities/);
  sync('published', 'v2');
  assert.match(sync('ack'), /acked 1/);
  assert.match(sync('link', 'note.txt', 'n1'), /^https:\/\/claude.ai\/test#f\w+-n1/);
  writeFileSync(join(repo, 'more.txt'), 'also changed');
  sync('build');
  assert.match(sync('plan'), /publish pending/);
  assert.match(sync('build'), /slug=test base_version=v2/);
  sync('published', 'v3');
  assert.match(sync('plan'), /^nothing to do/);
});

test('plan and build include staged changes and keep a literal replacement character in JSON', (t) => {
  const { repo, sync, state, published } = setup(t);
  const git = (...args) => execFileSync('git', args, { cwd: repo });
  git('add', 'note.txt');
  git('-c', 'user.name=test', '-c', 'user.email=test@example.com', '-c', 'commit.gpgsign=false', 'commit', '-qm', 'base');
  sync('build');
  published();
  writeFileSync(join(repo, 'note.txt'), 'staged \uFFFD\n');
  writeFileSync(join(repo, '-new.txt'), 'new\n');
  git('add', 'note.txt');
  assert.match(sync('plan'), /changed 2/);
  assert.match(sync('build'), /2 files/);
  const html = readFileSync(join(state, 'review.html'), 'utf8');
  assert.ok(!html.includes('\uFFFD'));
  const page = JSON.parse(html.match(/id="diff-data"[^>]*>(.*?)<\/script>/s)[1]);
  assert.equal(page.files.find(f => f.path === 'note.txt').hunks[0].lines.at(-1)[3], 'staged \uFFFD');
  sync('published', 'v3');
  assert.match(sync('plan'), /^nothing to do/);
});

test('named pages list their state, keep double spaces and reject unsafe remap inputs', (t) => {
  const { sync, invoke, state, repo } = setup(t);
  assert.deepEqual(JSON.parse(sync('pages')), []);
  const name = 'two  spaces.txt';
  const args = ['--scope', 'docs'];
  writeFileSync(join(repo, name), 'end\n');
  sync(...args, 'build', '--', name);
  const pages = JSON.parse(sync('pages'));
  assert.equal(pages[0].scope, 'docs');
  assert.equal(pages[0].pending, true);
  assert.deepEqual(Object.keys(JSON.parse(readFileSync(join(state, 'scopes/docs/files.json')))), [name]);
  writeFileSync(join(repo, name), 'new\nend\n');
  assert.match(invoke([...args, 'remap'], 'doc 3 n 1 ' + name + '\n'), /"line":2/);
  for (const invalid of ['doc 3 n 1 ../outside', 'doc 3 n 1 .git/config', 'doc x n 1 note.txt', 'doc 3 n 0 note.txt', 'doc 3 n 1 unknown']) {
    assert.throws(() => invoke([...args, 'remap'], invalid));
  }
  for (const bad of ['..', '.', '../else']) assert.throws(() => sync('--scope', bad, 'plan'));
  assert.throws(() => sync(...args, 'build', '--'));
  assert.deepEqual(JSON.parse(readFileSync(join(state, 'scopes/docs/paths.json'))), [name]);
});

test('a symlink is reviewed as a link and never snapshots its target', { skip: process.platform === 'win32' }, (t) => {
  const { sync, work, state, repo } = setup(t);
  writeFileSync(join(work, 'other'), 'outside-content');
  symlinkSync('../other', join(repo, 'alias'));
  sync('build');
  const snapshot = readFileSync(join(state, 'latest-snap.txt'), 'utf8');
  assert.equal(readFileSync(join(snapshot, 'alias'), 'utf8'), '../other');
  assert.doesNotMatch(readFileSync(join(state, 'review.html'), 'utf8'), /outside-content/);
});

test('a long changed list is cut at 20 names while db_query covers every path', (t) => {
  const { repo, sync, published } = setup(t);
  const names = Array.from({ length: 25 }, (_, i) => `file-${String(i).padStart(2, '0')}.txt`);
  for (const name of names) writeFileSync(join(repo, name), 'first\n');
  sync('build');
  published();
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

test('a repository before its first commit includes staged and untracked files', (t) => {
  const { work } = setup(t);
  const repo = join(work, 'new project');
  execFileSync('git', ['init', '-q', repo]);
  writeFileSync(join(repo, 'pending.txt'), 'not yet committed\n');
  execFileSync('git', ['add', 'pending.txt'], { cwd: repo });
  writeFileSync(join(repo, 'untracked.txt'), 'not staged\n');
  const output = execFileSync(process.execPath, [join(work, 'couch-review/scripts/sync.mjs'), repo, 'build'], { encoding: 'utf8' });
  assert.match(output, /2 files/);
  assert.match(output, /publish_files \(first\)/);
});
