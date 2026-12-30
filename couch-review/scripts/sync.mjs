// 사용: node sync.mjs <repo> [--scope <이름>] <명령>
//   pages               기본 페이지와 이름별 URL, 게시 상태를 JSON으로 출력한다.
//   registered <slug> <url> <version>  첫 게시 직후 댓글 DB 연결 전 상태를 기록한다.
//   plan                지난 게시 뒤 바뀐 파일과, 코멘트를 조회할 경로(db_query where)를 출력한다. 페이지 UI 만 바뀌었으면 "page UI changed", 바뀐 게 없으면 "nothing to do".
//   remap               stdin 의 코멘트 줄 "id version side line path" 로 줄 번호를 옮기고 db_write ops 를 출력한다.
//   build [--force]     페이지를 빌드한다. 내용이 같으면 게시를 건너뛰라고 출력한다. 새 비밀값 후보만 출력한다.
//   ack                 지금 비밀값 후보를 확인한 것으로 기록한다(다음부터 새 후보만 보인다).
//   published <version> 게시 결과 version 을 기록한다(다음 게시의 base_version).
//   link <path> [n<줄>|o<줄>]  페이지 링크를 출력한다.
import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { fileURLToPath } from 'node:url';
import { repository, revision, fileAt, fileHash, readJson as read, validScope, secretKey } from './repository.mjs';
import { pageHash } from './page.mjs';

const here = dirname(fileURLToPath(import.meta.url));
const argv = process.argv.slice(2);
const scopeAt = argv.slice(0, argv.includes('--') ? argv.indexOf('--') : argv.length).indexOf('--scope');
const scope = scopeAt === -1 ? null : argv[scopeAt + 1];
const rest = argv.filter((_, i) => scopeAt === -1 || (i !== scopeAt && i !== scopeAt + 1));
const [repoArg, command, ...params] = rest;
const { git, repo, baseState, state, paths } = repository(repoArg ?? '.', scope);
const scopeArgs = scope === null ? [] : ['--scope', scope];

const readJson = (name, fallback) => read(join(state, name), fallback);
const fileId = (path) => 'f' + createHash('sha1').update(path).digest('hex').slice(0, 8);

function pages() {
  const root = join(baseState, 'scopes');
  const names = existsSync(root) ? readdirSync(root, { withFileTypes: true })
    .filter(entry => entry.isDirectory() && validScope(entry.name)).map(entry => entry.name).sort() : [];
  const results = [];
  for (const name of [null, ...names]) {
    const directory = name === null ? baseState : join(root, name);
    const last = read(join(directory, 'last-build.json'), null);
    const artifact = read(join(directory, 'artifact.json'), null);
    const file = join(directory, 'url.txt');
    const url = existsSync(file) ? readFileSync(file, 'utf8').trim() : null;
    if (last || artifact || url || name) results.push({ scope: name, url, slug: artifact?.slug, version: artifact?.version, pending: Boolean(last?.pending || artifact?.needsDb) });
  }
  console.log(JSON.stringify(results));
}

function currentHashes(base) {
  const pathspec = paths();
  const names = [
    ...git(['diff', '--no-ext-diff', '--no-textconv', '--no-renames', '--name-only', '-z', base, ...pathspec]).split('\0'),
    ...git(['ls-files', '--others', '--exclude-standard', '-z', ...pathspec]).split('\0'),
  ].filter(Boolean);
  return Object.fromEntries(names.map(path => [path, fileHash(fileAt(repo, path))]));
}

function declaration(artifact) {
  console.log('declare_capabilities: slug=' + artifact.slug + ' base_version=' + artifact.version + ' {"db":{}}; verify db_list comments, then published <declare version>');
}

function plan() {
  const artifact = readJson('artifact.json', null);
  if (artifact?.needsDb) return declaration(artifact);
  const last = readJson('last-build.json', null);
  if ((artifact || existsSync(join(state, 'url.txt'))) && (!artifact?.slug || !artifact.version)) {
    console.log('incomplete page state: use get_artifact to recover the existing page before planning');
    return;
  }
  if (last === null) {
    console.log(existsSync(join(state, 'latest-snap.txt'))
      ? 'no last-build.json: query all comments (db_list comments), then remap'
      : 'no last-build.json: first build, run build (no remap)');
    return;
  }
  const { branch, base } = revision(git);
  const now = currentHashes(base);
  if (!artifact && last.pending !== false) {
    console.log('publish pending: check for a previous upload before retrying the first build (no remap)');
    return;
  }
  const changed = [...new Set([...Object.keys(now), ...Object.keys(last.files)])]
    .filter((path) => now[path] !== last.files[path])
    .sort();
  if (changed.length === 0 && last.pageHash !== pageHash()) {
    console.log('page UI changed: skip remap, run build');
    return;
  }
  if (!changed.length && last.base && (last.base !== base || last.branch !== branch)) {
    console.log('review base changed: run build');
    return;
  }
  if (!changed.length && (last.pending || !existsSync(join(state, 'review.html')))) {
    console.log('publish pending: check the live page before retrying build');
    return;
  }
  if (changed.length === 0) {
    console.log('nothing to do: no file changed since last build');
    return;
  }
  const more = changed.length > 20 ? ` (+${changed.length - 20} more)` : '';
  console.log(`changed ${changed.length}: ${changed.slice(0, 20).join(', ')}${more}`);
  const commented = new Set(readJson('comment-paths.json', []));
  const query = changed.filter((path) => Object.hasOwn(last.files, path) || commented.has(path));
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
  const result = spawnSync(process.execPath, [join(here, 'remap.mjs'), repo, '-', ...scopeArgs], { input, encoding: 'utf8', maxBuffer: 64 << 20 });
  if (result.error) throw result.error;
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
  const artifact = readJson('artifact.json', null);
  if (artifact?.needsDb) return declaration(artifact);
  const result = spawnSync(process.execPath, [join(here, 'build.mjs'), repo, ...scopeArgs, ...params], { encoding: 'utf8', maxBuffer: 64 << 20 });
  if (result.error) throw result.error;
  process.stdout.write(result.stdout);
  process.stderr.write(result.stderr);
  if (result.status !== 0) process.exit(result.status ?? 1);
  if (result.stdout.includes('publish: skip')) return;
  const page = JSON.stringify(join(state, 'review.html'));
  if (!artifact?.slug || !artifact?.version) {
    if (artifact || existsSync(join(state, 'url.txt'))) {
      console.log('incomplete page state: read get_artifact for the existing URL and record its slug and current version. Do not create another page.');
      return;
    }
    console.log(`publish_files (first): files=[{as:"index.html",path:${page}}] title icon=code; then registered <slug> <url> <version>, declare_capabilities {"db":{}}, verify db_list comments and published <declare version>`);
    return;
  }
  console.log(`publish_files: slug=${artifact.slug} base_version=${artifact.version} files=[{as:"index.html",path:${page}}]`);
}

function ack() {
  if (readJson('last-build.json', null)?.pending) throw new Error('confirm publication before ack');
  const pending = readJson('secrets-pending.json', []);
  const acked = new Set(readJson('secrets-ack.json', []).map(secretKey));
  for (const key of pending) acked.add(secretKey(key));
  writeFileSync(join(state, 'secrets-ack.json'), JSON.stringify([...acked].sort(), null, 2));
  console.log(`acked ${pending.length}`);
}

// Save the identity immediately. A failed capability declaration must retry
// against the same page, even if the next attempt starts in a new session.
function registered([slug, url, version]) {
  if (!slug || !version || !url || new URL(url).protocol !== 'https:') throw new Error('registered <slug> <https-url> <version>');
  const current = readJson('artifact.json', null);
  if (current?.slug && current.slug !== slug) throw new Error('scope already has a different page');
  const artifact = { ...current, slug, version, needsDb: true };
  writeFileSync(join(state, 'artifact.json'), JSON.stringify(artifact, null, 2));
  writeFileSync(join(state, 'url.txt'), url + '\n');
  declaration(artifact);
}

function published([version]) {
  if (!version) throw new Error('published <version>');
  const artifact = readJson('artifact.json', {});
  delete artifact.needsDb;
  if (!artifact.slug) throw new Error('run registered <slug> <url> <version> first');
  const last = readJson('last-build.json', null);
  if (last?.digest && last.digest !== createHash('sha256').update(readFileSync(join(state, 'review.html'))).digest('hex')) {
    throw new Error('review.html changed after build. Check the live version and rebuild.');
  }
  writeFileSync(join(state, 'artifact.json'), JSON.stringify({ ...artifact, version }, null, 2));
  if (last) writeFileSync(join(state, 'last-build.json'), JSON.stringify({ ...last, pending: false }, null, 2));
  console.log('recorded ' + version);
}

function link([path, line]) {
  const url = readFileSync(join(state, 'url.txt'), 'utf8').trim();
  console.log(`${url}#${fileId(path)}${line ? '-' + line : ''}`);
}

const commands = { pages, plan, remap, build, ack, registered, published, link };
if (!Object.hasOwn(commands, command)) {
  console.error(`commands: ${Object.keys(commands).join(', ')}`);
  process.exit(2);
}
commands[command](params);
