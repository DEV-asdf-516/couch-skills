// 사용: node sync.mjs <repo> [--scope <이름>] <명령>
//   plan                지난 게시 뒤 바뀐 파일과, 코멘트를 조회할 경로(db_query where)를 출력한다. 페이지 UI 만 바뀌었으면 "page UI changed", 바뀐 게 없으면 "nothing to do".
//   remap               stdin 의 코멘트 줄 "id version side line path" 로 줄 번호를 옮기고 db_write ops 를 출력한다.
//   build [--force]     페이지를 빌드한다. 내용이 같으면 게시를 건너뛰라고 출력한다. 새 비밀값 후보만 출력한다.
//   ack                 지금 비밀값 후보를 확인한 것으로 기록한다(다음부터 새 후보만 보인다).
//   published <version> 게시 결과 version 을 기록한다(다음 게시의 base_version).
//   link <path> [n<줄>|o<줄>]  페이지 링크를 출력한다.
import { execFileSync, spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { pageHash } from './page.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const argv = process.argv.slice(2);
const scopeAt = argv.indexOf('--scope');
const scope = scopeAt === -1 ? null : argv[scopeAt + 1];
const rest = argv.filter((_, i) => scopeAt === -1 || (i !== scopeAt && i !== scopeAt + 1));
const [repoArg, command, ...params] = rest;
const repo = resolve(repoArg ?? '.');
const scopeArgs = scope === null ? [] : ['--scope', scope];

const git = (args) => {
  try {
    return execFileSync('git', ['-c', 'core.quotepath=off', ...args], { cwd: repo, encoding: 'utf8', maxBuffer: 1 << 28 });
  } catch (error) {
    if (error.status === 1 && typeof error.stdout === 'string') return error.stdout;
    throw error;
  }
};
const baseState = join(resolve(repo, git(['rev-parse', '--git-dir']).trim()), 'couch-review');
const state = scope === null ? baseState : join(baseState, 'scopes', scope);
const readJson = (name, fallback) => {
  try { return JSON.parse(readFileSync(join(state, name), 'utf8')); } catch { return fallback; }
};
const fileId = (path) => 'f' + createHash('sha1').update(path).digest('hex').slice(0, 8);

function currentHashes() {
  const pathspec = scope === null ? [] : ['--', ...readJson('paths.json', [])];
  const names = [
    ...git(['diff', '--name-only', '-z', ...pathspec]).split('\0'),
    ...git(['ls-files', '--others', '--exclude-standard', '-z', ...pathspec]).split('\0'),
  ].filter(Boolean);
  const hashes = {};
  for (const path of names) {
    const full = join(repo, path);
    hashes[path] = existsSync(full) ? createHash('sha1').update(readFileSync(full)).digest('hex').slice(0, 12) : 'D';
  }
  return hashes;
}

function plan() {
  const last = readJson('last-build.json', null);
  if (last === null) {
    console.log(existsSync(join(state, 'latest-snap.txt'))
      ? 'no last-build.json: query all comments (db_list comments), then remap'
      : 'no last-build.json: first build, run build (no remap)');
    return;
  }
  const now = currentHashes();
  const changed = [...new Set([...Object.keys(now), ...Object.keys(last.files)])]
    .filter((path) => now[path] !== last.files[path])
    .sort();
  if (changed.length === 0 && last.pageHash !== pageHash()) {
    console.log('page UI changed: skip remap, run build');
    return;
  }
  if (changed.length === 0) {
    console.log('nothing to do: no file changed since last build');
    return;
  }
  const more = changed.length > 20 ? ` (+${changed.length - 20} more)` : '';
  console.log(`changed ${changed.length}: ${changed.slice(0, 20).join(', ')}${more}`);
  const commented = new Set(readJson('comment-paths.json', []));
  const query = changed.filter((path) => path in last.files || commented.has(path));
  if (query.length === 0) {
    console.log('remap: skip (no changed file was on the page)');
    return;
  }
  for (let i = 0; i < query.length; i += 30) {
    console.log('db_query comments where: ' + JSON.stringify([{ field: 'path', op: 'in', value: query.slice(i, i + 30) }]));
  }
  console.log('then: printf "id version side line path\\n..." | sync.mjs remap');
}

function remap() {
  const input = readFileSync(0, 'utf8');
  const result = spawnSync('node', [join(here, 'remap.mjs'), repo, '-', ...scopeArgs], { input, encoding: 'utf8' });
  if (result.status !== 0) {
    process.stderr.write(result.stderr);
    process.exit(result.status ?? 1);
  }
  const updates = readJson('updates.json', []);
  if (updates.length === 0) {
    console.log('remap: no line moved');
    return;
  }
  for (let i = 0; i < updates.length; i += 50) {
    const ops = updates.slice(i, i + 50).map((w) => ({ op: 'update', path: `comments/${w.doc_id}`, data: w.data, ifVersion: w.if_version }));
    console.log('db_write ops: ' + JSON.stringify(ops));
  }
}

function build() {
  const result = spawnSync('node', [join(here, 'build.mjs'), repo, ...scopeArgs, ...params], { encoding: 'utf8' });
  process.stdout.write(result.stdout);
  process.stderr.write(result.stderr);
  if (result.status !== 0) process.exit(result.status ?? 1);
  if (result.stdout.includes('publish: skip')) return;
  const artifact = readJson('artifact.json', null);
  const page = join(state, 'review.html');
  if (artifact === null) {
    console.log(`publish_files (first): files=[{as:"index.html",path:"${page}"}] title icon=code; then declare_capabilities {"db":{}} base_version=<publish version>; then sync.mjs published <declare version> after writing artifact.json slug`);
    return;
  }
  console.log(`publish_files: slug=${artifact.slug} base_version=${artifact.version} files=[{as:"index.html",path:"${page}"}]`);
}

function ack() {
  const pending = readJson('secrets-pending.json', []);
  const acked = new Set(readJson('secrets-ack.json', []));
  for (const key of pending) acked.add(key);
  writeFileSync(join(state, 'secrets-ack.json'), JSON.stringify([...acked].sort(), null, 2));
  console.log(`acked ${pending.length}`);
}

function published([version]) {
  if (!version) throw new Error('published <version>');
  const artifact = readJson('artifact.json', {});
  if (!artifact.slug) throw new Error('artifact.json 에 slug 가 없다: {"slug": "..."} 를 먼저 쓴다');
  writeFileSync(join(state, 'artifact.json'), JSON.stringify({ ...artifact, version }, null, 2));
  console.log(`recorded ${version}`);
}

function link([path, line]) {
  const url = readFileSync(join(state, 'url.txt'), 'utf8').trim();
  console.log(`${url}#${fileId(path)}${line ? '-' + line : ''}`);
}

const commands = { plan, remap, build, ack, published, link };
if (!(command in commands)) {
  console.error(`commands: ${Object.keys(commands).join(', ')}`);
  process.exit(2);
}
commands[command](params);
