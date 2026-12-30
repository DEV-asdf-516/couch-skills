// 사용: node build.mjs <repo> [--scope <이름> -- <경로...>]
// 커밋 전 변경(추적 파일 diff + 추적 안 하는 새 파일)을 리뷰 페이지로 만든다.
// 결과와 상태는 <git-dir>/couch-review/ 에 둔다: review.html, snaps/<시각>/, latest-snap.txt, files.json.
// --scope 를 주면 상태를 <git-dir>/couch-review/scopes/<이름>/ 에 따로 두고, -- 뒤 경로(git pathspec)의 변경만 싣는다.
// 경로 목록은 그 상태 폴더의 paths.json 에 남아 다음 빌드에서 경로를 생략하면 그대로 쓴다.
import { repository, revision, fileAt, fileHash, safePath, readJson, secretKey } from './repository.mjs';
import { createHash } from 'node:crypto';
import { existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { basename, dirname, join } from 'node:path';
import { pageHash, pageShell } from './page.mjs';
import { collectRefs } from './refs.mjs';
import { collectJavaRefs } from './refs-java.mjs';
import { collectPythonRefs } from './refs-python.mjs';

const args = process.argv.slice(2);
const dashes = args.indexOf('--');
const head = dashes === -1 ? args : args.slice(0, dashes);
const scopeAt = head.indexOf('--scope');
const scope = scopeAt === -1 ? null : head[scopeAt + 1];
const directory = head.find((a, i) => !a.startsWith('--') && (scopeAt === -1 || i !== scopeAt + 1)) ?? '.';
const { git, repo, state, paths } = repository(directory, scope);
const scoped = paths(dashes === -1 ? null : args.slice(dashes + 1));
const { branch, head: commit, base } = revision(git);
const diff = ['diff', '--no-color', '--no-ext-diff', '--no-textconv', '--no-renames', '--unified=1000000'];
const chunks = [git([...diff, base, ...scoped])];
const untracked = git(['ls-files', '--others', '--exclude-standard', '-z', ...scoped]).split('\0').filter(Boolean);
for (const path of untracked) {
  chunks.push(git([...diff, '--no-index', '--', '/dev/null', path]));
}
mkdirSync(state, { recursive: true });

// git 은 따옴표·제어문자 경로를 "..." 와 8진 이스케이프로 감싼다. 원래 UTF-8 경로로 되돌린다.
const unquote = (raw) => {
  const text = raw.replace(/\t$/, '');
  if (!text.startsWith('"')) return text;
  const bytes = [];
  const body = text.slice(1, text.lastIndexOf('"'));
  const named = { n: 10, t: 9, r: 13, '"': 34, '\\': 92, a: 7, b: 8, f: 12, v: 11 };
  for (let i = 0; i < body.length; i++) {
    if (body[i] !== '\\') {
      const character = String.fromCodePoint(body.codePointAt(i));
      bytes.push(...Buffer.from(character));
      i += character.length - 1;
      continue;
    }
    const octal = body.slice(i + 1, i + 4);
    if (/^[0-7]{3}$/.test(octal)) { bytes.push(parseInt(octal, 8)); i += 3; continue; }
    bytes.push(named[body[i + 1]] ?? body.charCodeAt(i + 1)); i++;
  }
  return Buffer.from(bytes).toString('utf8');
};

const files = [];
for (const block of chunks.join('\n').split(/^(?=diff --git )/m)) {
  if (!block.startsWith('diff --git ')) continue;
  const rows = block.split('\n');
  const plus = rows.find((r) => r.startsWith('+++ '));
  const minus = rows.find((r) => r.startsWith('--- '));
  const header = rows[0].match(/^diff --git ("?a\/.+"?) ("?b\/.+"?)$/);
  let path = header ? unquote(header[2]).slice(2) : rows[0];
  let status = rows.some(r => r.startsWith('new file mode ')) ? 'A' : rows.some(r => r.startsWith('deleted file mode ')) ? 'D' : 'M';
  if (plus && plus !== '+++ /dev/null') path = unquote(plus.slice(4)).slice(2);
  else if (minus && minus !== '--- /dev/null') path = unquote(minus.slice(4)).slice(2);
  if (minus === '--- /dev/null') status = 'A';
  if (plus === '+++ /dev/null') status = 'D';
  const file = {
    id: 'f' + createHash('sha1').update(path).digest('hex').slice(0, 8),
    path,
    status,
    add: 0,
    del: 0,
    binary: rows.some((r) => r.startsWith('Binary files ')),
    hunks: [],
  };
  let hunk = null;
  let o = 0;
  let n = 0;
  for (const row of rows) {
    const at = row.match(/^@@ -(\d+)(?:,\d+)? \+(\d+)(?:,\d+)? @@ ?(.*)$/);
    if (at) {
      o = Number(at[1]);
      n = Number(at[2]);
      hunk = { h: row.replace(/^(@@[^@]*@@).*$/, '$1'), ctx: at[3], lines: [] };
      file.hunks.push(hunk);
      continue;
    }
    if (!hunk) continue;
    const t = row[0];
    const s = row.slice(1);
    if (t === ' ') hunk.lines.push([' ', o++, n++, s]);
    else if (t === '-') { hunk.lines.push(['-', o++, 0, s]); file.del++; }
    else if (t === '+') { hunk.lines.push(['+', 0, n++, s]); file.add++; }
  }
  // 확인 표시는 이 값이 같을 때만 유지된다. 확인 뒤 파일이 바뀌면 페이지가 확인을 푼다.
  file.hash = createHash('sha1').update(JSON.stringify(file.hunks)).digest('hex').slice(0, 12);
  files.push(file);
}
files.sort((a, b) => a.path.localeCompare(b.path));

const repoName = basename(git(['rev-parse', '--show-toplevel']).trim()) + (scope === null ? '' : ` ${scope}`);
const data = {
  generatedAt: new Date().toISOString(),
  repo: repoName,
  branch,
  head: commit,
  files,
  refs: null,
};
// 언어별 참조 결과를 하나로 합친다. 파일 번호는 앞 결과 뒤로 밀어 붙인다.
function mergeRefs(parts) {
  const found = parts.filter(Boolean);
  if (!found.length) return null;
  const merged = { paths: [], symbols: [], snippets: {} };
  for (const part of found) {
    const base = merged.paths.length;
    const shift = (packed) => (packed ? packed.split('|').map((g) => { const at = g.indexOf(':'); return `${Number(g.slice(0, at)) + base}${g.slice(at)}`; }).join('|') : '');
    merged.paths.push(...part.paths);
    for (const [name, defs, refs] of part.symbols) merged.symbols.push([name, shift(defs), shift(refs)]);
    for (const [p, lines] of Object.entries(part.snippets)) merged.snippets[Number(p) + base] = lines;
  }
  return merged;
}
const refsStarted = Date.now();
try {
  const live = files.filter((f) => f.status !== 'D');
  data.refs = mergeRefs([collectRefs(repo, live), collectJavaRefs(repo, files), collectPythonRefs(repo, files)]);
} catch (error) {
  console.log(`refs skipped: ${error.message}`);
}
// 정의가 변경 없는 파일에 있거나(참조 시트에서 정의로 이동), 코멘트(해결된 것 포함)가 변경 목록에서 빠진 파일에 있으면
// 그 파일 전체를 읽기 전용으로 싣는다. 코멘트 파일이 작업 트리에서 없어졌으면 내용 없이(gone) 실어 코멘트만 보이게 한다. 코멘트 경로는 remap.mjs 가 남긴 comment-paths.json.
data.context = [];
{
  const shownPaths = new Set(files.map((f) => f.path));
  const ctxPaths = new Set();
  if (data.refs) for (const [, defs] of data.refs.symbols) for (const group of defs.split('|').filter(Boolean)) {
    const path = data.refs.paths[Number(group.slice(0, group.indexOf(':')))];
    if (path && !shownPaths.has(path)) ctxPaths.add(path);
  }
  const commentPaths = readJson(join(state, 'comment-paths.json'), []);
  for (const path of commentPaths) {
    if (typeof path !== 'string' || shownPaths.has(path)) continue;
    if (!safePath(path)) continue;
    ctxPaths.add(path);
  }
  for (const path of [...ctxPaths].sort()) {
    const id = 'f' + createHash('sha1').update(path).digest('hex').slice(0, 8);
    if (!safePath(path)) continue;
    const bytes = fileAt(repo, path);
    if (bytes === null || bytes.includes(0)) {
      if (commentPaths.includes(path)) data.context.push({ id, path, status: 'C', ctx: true, gone: true, add: 0, del: 0, binary: false, hunks: [] });
      continue;
    }
    const lines = bytes.toString('utf8').split('\n');
    if (lines[lines.length - 1] === '') lines.pop();
    data.context.push({
      id, path, status: 'C', ctx: true, add: 0, del: 0, binary: false,
      hunks: [{ h: '', ctx: '', lines: lines.map((line, i) => [' ', i + 1, i + 1, line]) }],
    });
  }
}
const json = JSON.stringify(data).replace(/</g, '\\u003c').replace(/\uFFFD/g, '\\uFFFD');
// 지난 빌드와 내용(생성 시각 제외)과 페이지 껍데기(템플릿·댓글 모듈)가 같으면 스냅샷을 바꾸지 않고 게시를 건너뛰게 한다.
const lastBuildFile = join(state, 'last-build.json');
const dataHash = createHash('sha1').update(JSON.stringify({ ...data, generatedAt: '' })).digest('hex');
const shellHash = pageHash();
const lastBuild = readJson(lastBuildFile, null);
const page = join(state, 'review.html');
const unchanged = lastBuild?.pending !== undefined && lastBuild.dataHash === dataHash && lastBuild.pageHash === shellHash && existsSync(page);
const retry = unchanged && lastBuild.pending && !head.includes('--force');
if (unchanged && !lastBuild.pending && !head.includes('--force')) {
  console.log('state: ' + state);
  console.log('publish: skip (unchanged since last publication)');
  process.exit(0);
}
const html = pageShell()
  .replace('__REPO__', () => repoName.replace(/[&<>]/g, '').replace(/\uFFFD/g, '&#xFFFD;'))
  .replace('/*__DATA__*/', () => json);
const fileHashes = Object.create(null);
const snap = join(state, 'snaps', String(Date.now()));
if (!retry) {
  for (const f of files) {
    const bytes = f.status === 'D' ? null : fileAt(repo, f.path);
    fileHashes[f.path] = fileHash(bytes);
    if (bytes === null) continue;
    mkdirSync(dirname(join(snap, f.path)), { recursive: true });
    writeFileSync(join(snap, f.path), bytes);
  }
  writeFileSync(page, html);
  writeFileSync(join(state, 'files.json'), JSON.stringify(Object.fromEntries(files.map((f) => [f.path, f.id])), null, 2));
  writeFileSync(join(state, 'latest-snap.txt'), snap);
}
if (scope !== null && dashes !== -1) writeFileSync(join(state, 'paths.json'), JSON.stringify(scoped.slice(1), null, 2));
const envChanged = retry ? lastBuild.envChanged : Object.keys(fileHashes).filter((path) => /(^|\/)\.env/.test(path) && lastBuild?.files?.[path] !== fileHashes[path]);
if (!retry) {
  const digest = createHash('sha256').update(html).digest('hex');
  const record = { dataHash, pageHash: shellHash, files: fileHashes, branch, base, digest, pending: true, envChanged };
  writeFileSync(lastBuildFile, JSON.stringify(record, null, 2));
} else if (lastBuild.digest !== createHash('sha256').update(readFileSync(page)).digest('hex')) {
  throw new Error('review.html changed after build. Run build --force and inspect the candidates again.');
}

// The complete diff, including context and removed lines, is published.
const SECRET = new RegExp([
  /(?:api[_-]?key|secret|passw(?:or)?d|token|private[_-]?key)\w*["']?\s*[:=]\s*["'`][^"'`\s]{8,}/.source,
  /^\s*[A-Z0-9_]*(?:KEY|SECRET|TOKEN|PASSWORD)[A-Z0-9_]*\s*=\s*\S{8,}/.source,
  /BEGIN [A-Z ]*PRIVATE KEY|sk-[A-Za-z0-9_-]{16,}|gh[pousr]_[A-Za-z0-9]{20,}|AKIA[0-9A-Z]{16}|xox[baprs]-|eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}/.source,
].join('|'), 'i');
// 줄 번호가 밀려도 같은 후보로 보도록 경로와 줄 내용을 키로 쓴다. sync.mjs ack 로 확인한 키는 다시 출력하지 않는다.
const hits = [];
const hit = (path, n, text, note) => hits.push({
  key: secretKey(path + '\t' + text.trim()),
  line: path + ':' + n + note,
});
for (const f of files) for (const h of f.hunks) for (const [t, o, n, s] of h.lines) {
  if (SECRET.test(s)) hit(f.path, t === '-' ? o : n, s, t === '-' ? ' (삭제)' : '');
}
for (const f of data.context) for (const [, , n, s] of f.hunks[0]?.lines ?? []) {
  if (SECRET.test(s)) hit(f.path, n, s, ' (변경 없음)');
}
// 참조 목록에 실리는, 변경 없는 파일의 줄도 본다.
for (const [p, lines] of Object.entries(data.refs?.snippets ?? {})) for (const [n, s] of Object.entries(lines)) {
  if (SECRET.test(s)) hit(data.refs.paths[p], n, s, ' (참조)');
}
const acked = new Set(readJson(join(state, 'secrets-ack.json'), []).map(secretKey));
const fresh = hits.filter((h) => !acked.has(h.key));
writeFileSync(join(state, 'secrets-pending.json'), JSON.stringify(fresh.map((h) => h.key), null, 2));

console.log(`state: ${state}`);
console.log(`page: ${join(state, 'review.html')}`);
console.log(`${files.length} files, ${files.reduce((s, f) => s + f.add, 0)}+ ${files.reduce((s, f) => s + f.del, 0)}-, ${(html.length / 1024).toFixed(0)} KB`);
console.log(`refs: ${data.refs ? `${data.refs.symbols.length} symbols, ${((Date.now() - refsStarted) / 1000).toFixed(1)}s` : 'none'}`);
if (envChanged.length > 0) console.log(`env files changed (open and check): ${envChanged.join(', ')}`);
console.log(`secret candidates: ${hits.length} (new ${fresh.length})`);
for (const h of fresh) console.log('  ' + h.line);
