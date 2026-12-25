import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, statSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const SKILLS = ['couch-report', 'couch-prose', 'couch-handover', 'couch-review', 'couch-toss'];
const node = (args, options = {}) => spawnSync(process.execPath, args, { encoding: 'utf8', ...options });

function violatingReport(dir, count) {
  const report = JSON.parse(readFileSync(join(root, 'couch-report/tests/fixtures/perf.json'), 'utf8'));
  report.actions[1].do = '{e:ent-step}  단계 구간별 소요 시간 측정';
  for (let i = 0; i < count; i++) {
    report.findings.push({ id: `f-m-${i}`, kind: 'status', claim: `{e:ent-batch} 상태 ${String.fromCharCode(0xac00 + i)}`, conditions: [], certainty: 'observed', evidenceRefs: [], actionRefs: ['a-cache'] });
  }
  const path = join(dir, 'report.json');
  writeFileSync(path, JSON.stringify(report, null, 2));
  return path;
}

const diagnostics = (stdout) => JSON.parse(stdout).diagnostics.map(({ ruleId, astPath, field }) => `${ruleId} ${astPath} ${field}`).sort();

test('couch-report redundant validation: a lint after fix repeats the diagnostics fix already printed', () => {
  const dir = mkdtempSync(join(tmpdir(), 'matrix-report-'));
  const env = { PATH: process.env.PATH, HOME: dir, COUCH_REPORT_HOME: join(dir, 'home') };
  const cli = join(root, 'couch-report/scripts/cli.mjs');
  const path = violatingReport(dir, 5);
  assert.equal(node([cli, 'freeze', path], { env }).status, 0);
  const fix = node([cli, 'fix', path, '--json'], { env });
  const lint = node([cli, 'lint', path, '--json'], { env });
  assert.equal(fix.status, lint.status);
  assert.ok(diagnostics(fix.stdout).length >= 5);
  assert.deepEqual(diagnostics(fix.stdout), diagnostics(lint.stdout));
});

test('couch-report redundant validation: export runs lint first and stops before rendering', () => {
  const dir = mkdtempSync(join(tmpdir(), 'matrix-export-'));
  const env = { PATH: process.env.PATH, HOME: dir, COUCH_REPORT_HOME: join(dir, 'home') };
  const cli = join(root, 'couch-report/scripts/cli.mjs');
  const path = violatingReport(dir, 3);
  node([cli, 'freeze', path], { env });
  const exported = node([cli, 'export', path], { env });
  assert.match(exported.stdout, /^export: FAIL errors=3/m);
  assert.equal((exported.stdout.match(/^PROSE-011 /gm) ?? []).length, 3);
  assert.deepEqual(readdirSync(dir).filter((name) => /\.html?$/.test(name)), []);
});

test('couch-prose cache and retry: --rules prints the same bytes every time and a kept exception is reported again', () => {
  const check = join(root, 'couch-prose/check.mjs');
  const first = node([check, '--rules']);
  assert.equal(first.status, 0);
  assert.equal(node([check, '--rules']).stdout, first.stdout);
  assert.doesNotMatch(first.stdout, /\d{4}-\d{2}-\d{2}|\d{2}:\d{2}:\d{2}/);
  const file = join(mkdtempSync(join(tmpdir(), 'matrix-prose-')), 'text.md');
  writeFileSync(file, '요약하면 배치 작업이 끝났습니다.\n');
  const runs = [node([check, file]), node([check, file])];
  for (const run of runs) assert.match(run.stdout, /^PROSE-008 \S+:1 "요약하면"/m);
  assert.equal(runs[0].stdout, runs[1].stdout);
});

test('cross-skill: couch-report reads the prose rule texts from couch-prose and keeps no copy of them', () => {
  const integrity = readFileSync(join(root, 'couch-report/scripts/lib/integrity.mjs'), 'utf8');
  assert.match(integrity, /\['rules\.json', 'load\.mjs'\]\.map\(\(file\) => join\(SHARED_PROSE, file\)\)/);
  const texts = [];
  const collect = (value) => {
    if (typeof value === 'string') {
      if (value.length > 25) texts.push(value);
    } else if (value && typeof value === 'object') Object.values(value).forEach(collect);
  };
  collect(JSON.parse(readFileSync(join(root, 'couch-prose/rules.json'), 'utf8')));
  assert.ok(texts.length >= 10);
  const copies = [];
  const walk = (dir) => {
    for (const entry of readdirSync(dir, { withFileTypes: true })) {
      if (entry.name === 'node_modules' || entry.name === 'tests' || entry.name.startsWith('.')) continue;
      const path = join(dir, entry.name);
      if (entry.isDirectory()) walk(path);
      else if (/\.(json|mjs|md)$/.test(entry.name)) {
        const text = readFileSync(path, 'utf8');
        if (texts.some((rule) => text.includes(rule))) copies.push(path.slice(root.length));
      }
    }
  };
  walk(join(root, 'couch-report'));
  const generated = readFileSync(join(root, 'couch-report/references/rules.md'), 'utf8');
  assert.match(generated, /^Generated from rules\/rules\.json, rules\/groups\/\*\.json and \.\.\/couch-prose\/rules\.json by scripts\/rules-doc\.mjs\./m);
  assert.doesNotMatch(readFileSync(join(root, 'couch-report/SKILL.md'), 'utf8'), /references\/rules\.md/);
  assert.deepEqual(copies, ['couch-report/references/rules.md']);
});

test('agent overhead: only couch-toss defines a sub-agent', () => {
  const withAgents = SKILLS.filter((skill) => existsSync(join(root, skill, 'agents')));
  assert.deepEqual(withAgents, ['couch-toss']);
  for (const skill of SKILLS) assert.doesNotMatch(readFileSync(join(root, skill, 'SKILL.md'), 'utf8'), /\bAgent\(|subagent_type/);
});

test('couch-handover prompt bloat: every selection error code has one row in schema.md, so a code is found without reading the file', () => {
  const src = join(root, 'couch-handover/src');
  const modules = readdirSync(join(src, 'resolver'), { recursive: true }).filter((file) => file.endsWith('.rs'));
  const resolver = ['resolver.rs', ...modules.map((file) => join('resolver', file))]
    .map((file) => readFileSync(join(src, file), 'utf8')).join('\n');
  const schema = readFileSync(join(root, 'couch-handover/references/schema.md'), 'utf8');
  const codes = [...new Set([...resolver.matchAll(/Error::selection\(\s*"([A-Z_]+)"/g)].map((match) => match[1]))];
  assert.ok(codes.length >= 5);
  for (const code of codes) {
    const rows = schema.split('\n').filter((line) => line.startsWith(`| \`${code}\` |`));
    assert.ok(rows.length >= 1, code);
    for (const row of rows) assert.ok(Buffer.byteLength(row) < 400, code);
  }
  assert.ok(statSync(join(root, 'couch-handover/references/schema.md')).size > 30_000);
});

test('couch-handover retry: AMBIGUOUS_SESSION names every candidate on one stderr line', { timeout: 600_000 }, () => {
  const build = spawnSync('cargo', ['build', '--release', '--locked', '--manifest-path', join(root, 'couch-handover/Cargo.toml')], { encoding: 'utf8' });
  assert.equal(build.status, 0, build.stderr);
  const bin = join(root, 'couch-handover/target/release/couch-handover');
  const sizes = [5, 40].map((count) => {
    const dir = mkdtempSync(join(tmpdir(), 'matrix-handover-'));
    for (const name of ['home', 'work']) mkdirSync(join(dir, name));
    for (let i = 0; i < count; i++) {
      const project = join(dir, `claude/projects/-work-p${i}`);
      mkdirSync(project, { recursive: true });
      const row = { type: 'user', uuid: `u${i}`, parentUuid: null, sessionId: 's-same', timestamp: new Date(Date.UTC(2026, 4, 1, 0, i)).toISOString(), version: '2.1.300', cwd: `/work/p${i}`, isSidechain: false, message: { role: 'user', content: 'hello' }, origin: { kind: 'human' } };
      writeFileSync(join(project, 's-same.jsonl'), `${JSON.stringify(row)}\n`);
    }
    const run = spawnSync(bin, ['--session', 's-same'], { cwd: join(dir, 'work'), env: { HOME: join(dir, 'home'), CLAUDE_CONFIG_DIR: join(dir, 'claude'), CODEX_HOME: join(dir, 'codex') }, encoding: 'utf8' });
    assert.equal(run.status, 3);
    assert.equal(run.stderr.trimEnd().split('\n').length, 1);
    assert.match(run.stderr, new RegExp(`^error\\[AMBIGUOUS_SESSION\\]: ${count} sessions match`));
    assert.equal((run.stderr.match(/claude - s-same /g) ?? []).length, count);
    return Buffer.byteLength(run.stderr);
  });
  assert.ok(sizes[1] > sizes[0] * 4, String(sizes));
});
