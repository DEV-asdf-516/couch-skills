import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { cpSync, existsSync, lstatSync, mkdirSync, mkdtempSync, readdirSync, readFileSync, readlinkSync, realpathSync, statSync, symlinkSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath, pathToFileURL } from 'node:url';
import { Script } from 'node:vm';
import { pageShell } from '../couch-review/scripts/page.mjs';

const root = fileURLToPath(new URL('..', import.meta.url));
const manifest = JSON.parse(readFileSync(join(root, 'package.json'), 'utf8'));
const platform = `${process.platform}-${process.arch}`;
const tempDir = () => realpathSync(mkdtempSync(join(tmpdir(), 'couch-skills-')));

function packedFiles() {
  const pack = spawnSync('npm', ['pack', '--dry-run', '--json'], { cwd: root, encoding: 'utf8' });
  assert.equal(pack.status, 0, pack.stderr);
  return Object.values(JSON.parse(pack.stdout))[0].files.map((file) => file.path);
}

function unpacked() {
  const dir = join(tempDir(), 'node_modules/couch-skills');
  for (const path of packedFiles()) cpSync(join(root, path), join(dir, path));
  return dir;
}

function install(dir, home, ...skills) {
  return spawnSync(process.execPath, [join(dir, 'bin/couch-skills.mjs'), 'install', ...skills], { encoding: 'utf8', env: { ...process.env, HOME: home } });
}

function addBinary(dir, skill, output = skill) {
  const binary = join(tempDir(), skill);
  writeFileSync(binary, `#!/bin/sh\necho ${output}\n`);
  const made = spawnSync(process.execPath, [join(root, 'npm/platform-package.mjs'), skill, platform, binary, join(dir, '..')], { encoding: 'utf8' });
  assert.equal(made.status, 0, made.stderr);
}

function binaryOutput(home, skill) {
  const installed = join(home, '.claude/skills', skill, 'bin', skill);
  assert.ok(statSync(installed).mode & 0o100);
  return spawnSync(installed, { encoding: 'utf8' }).stdout;
}

test('binary package versions match the version of their crate', () => {
  const expected = {};
  for (const skill of ['couch-handover', 'couch-toss']) {
    const crate = readFileSync(join(root, skill, 'Cargo.toml'), 'utf8').match(/^version = "(.+)"$/m)[1];
    for (const name of ['darwin-arm64', 'darwin-x64', 'linux-arm64', 'linux-x64']) expected[`${skill}-${name}`] = crate;
  }
  assert.deepEqual(manifest.optionalDependencies, expected);
});

test('the tarball holds every skill and the report lockfile, without tests or dependencies', () => {
  const files = packedFiles();
  for (const path of ['couch-review/SKILL.md', 'couch-report/SKILL.md', 'couch-report/package-lock.json', 'couch-prose/SKILL.md', 'couch-proxy/SKILL.md', 'couch-proxy/cli.mjs', 'couch-proxy/couch-proxy.cmd', 'couch-proxy/proxy/advisor_proxy.py', 'couch-proxy/proxy/couch_usage.py', 'couch-proxy/proxy/couch_stats.py', 'couch-proxy/proxy/mitm_addon.py', 'couch-proxy/proxy/supervise.py', 'couch-handover/SKILL.md', 'couch-toss/SKILL.md', 'couch-toss/README.md', 'couch-toss/references/protocol.md', 'couch-comments/load.mjs', 'LICENSE']) assert.ok(files.includes(path), path);
  assert.deepEqual(files.filter((path) => /(^|\/)(node_modules|tests|target|\.DS_Store|__pycache__)(\/|$)/.test(path)), []);
});

test('the packed review UI assembles the same standalone script as the source tree', async () => {
  const dir = unpacked();
  const packed = await import(pathToFileURL(join(dir, 'couch-review/scripts/page.mjs')));
  const html = packed.pageShell();
  assert.equal(html, pageShell());
  assert.doesNotMatch(html, /__(?:COMMENTS|REVIEW|STYLES|REPLIES|EDITOR|COMPOSER|COUCH_COMMENTS_CSS)__/);
  const script = html.split('<script>').at(-1).split('</script>')[0];
  assert.doesNotThrow(() => new Script(script));
});

test('install links a working skill and can be repeated', () => {
  const dir = unpacked();
  const home = tempDir();
  for (let count = 0; count < 2; count += 1) {
    const result = install(dir, home, 'couch-prose');
    assert.equal(result.status, 0, result.stderr);
  }
  const link = join(home, '.claude/skills/couch-prose');
  assert.equal(readlinkSync(link), join(home, '.claude/couch-skills/couch-prose'));
  assert.equal(spawnSync(process.execPath, [join(link, 'check.mjs'), '--rules']).status, 0);
  assert.ok(!existsSync(join(home, '.claude/skills/couch-review')));
});

test('couch-proxy installs as an executable CLI and leaves settings alone until setup', () => {
  const dir = unpacked();
  const home = tempDir();
  const settings = join(home, '.claude/settings.json');
  mkdirSync(join(home, '.claude'), { recursive: true });
  writeFileSync(settings, '{}');
  const result = install(dir, home, 'couch-proxy');
  assert.equal(result.status, 0, result.stderr);
  const skill = join(home, '.claude/skills/couch-proxy');
  // Windows runs the .cmd launcher through cmd.exe, whose /s strips the outer quotes; macOS and Linux run the shell launcher directly.
  const help = process.platform === 'win32'
    ? spawnSync('cmd.exe', ['/d', '/s', '/c', `""${join(skill, 'couch-proxy.cmd')}" --help"`], { encoding: 'utf8', windowsVerbatimArguments: true })
    : spawnSync(join(skill, 'couch-proxy'), ['--help'], { encoding: 'utf8' });
  if (process.platform !== 'win32') assert.ok(statSync(join(skill, 'couch-proxy')).mode & 0o100);
  assert.equal(help.status, 0, help.stderr);
  assert.match(help.stdout, /couch-proxy setup/);
  assert.equal(readFileSync(settings, 'utf8'), '{}');
});

test('proxy stats reads existing and rotated logs without setup or running a legacy script', () => {
  const home = tempDir();
  const dir = join(home, 'legacy [proxy]');
  mkdirSync(dir);
  writeFileSync(join(dir, 'advisor_proxy.py'), 'raise RuntimeError("unexpected legacy script")');
  const row = JSON.stringify({ ts: new Date().toISOString(), status: 200, outcome: 'ok' });
  writeFileSync(join(dir, 'advisor-proxy.jsonl'), [row, 'null', 'partial', '{"ts":"wrong"}'].join('\n'));
  writeFileSync(join(dir, 'advisor-proxy.jsonl.1'), row);
  const env = { ...process.env, HOME: home, COUCH_PROXY_DIR: dir };
  const stats = (...args) => spawnSync(process.execPath, [join(root, 'couch-proxy/cli.mjs'), 'stats', ...args], { env, encoding: 'utf8' });
  const weekly = stats('--weekly');
  assert.equal(weekly.status, 0, weekly.stderr);
  assert.match(weekly.stdout, /^\d{4}-W\d{2}\s+2\s/m);
  assert.equal(stats('--days', '0').status, 2);
  assert.equal(existsSync(join(dir, 'couch-proxy.json')), false);
  assert.equal(existsSync(join(home, '.claude/settings.json')), false);
});

test('couch-skills proxy forwards to the installed CLI, and disable leaves a route it has no record of', () => {
  const dir = unpacked();
  const home = tempDir();
  assert.equal(install(dir, home, 'couch-proxy').status, 0);
  const settings = join(home, '.claude/settings.json');
  const proxy = (...args) => spawnSync(process.execPath, [join(dir, 'bin/couch-skills.mjs'), 'proxy', ...args], { encoding: 'utf8', env: { ...process.env, HOME: home } });
  const route = { HTTPS_PROXY: 'http://127.0.0.1:8789', NO_PROXY: 'localhost', NODE_EXTRA_CA_CERTS: '/ca.pem' };
  const unrecorded = JSON.stringify({ model: 'opus', env: { FOO: '1', ...route } });
  writeFileSync(settings, unrecorded);
  const blind = proxy('disable');
  assert.equal(blind.status, 0);
  assert.match(blind.stdout, /no record of what setup changed/);
  assert.equal(readFileSync(settings, 'utf8'), unrecorded);
  const other = JSON.stringify({ env: { ...route, HTTPS_PROXY: 'http://corp:3128' } });
  writeFileSync(settings, other);
  const kept = proxy('disable');
  assert.equal(kept.status, 0);
  assert.match(kept.stdout, /left unchanged/);
  assert.equal(readFileSync(settings, 'utf8'), other);
});

test('couch-skills proxy disable puts back the values setup replaced and keeps the file mode', () => {
  const dir = unpacked();
  const home = tempDir();
  assert.equal(install(dir, home, 'couch-proxy').status, 0);
  const settings = join(home, '.claude/settings.json');
  const state = join(home, '.claude/advisor-proxy/couch-proxy.json');
  mkdirSync(join(home, '.claude/advisor-proxy'), { recursive: true });
  const routed = { HTTPS_PROXY: 'http://127.0.0.1:8789', NO_PROXY: 'corp,localhost,127.0.0.1,::1', NODE_EXTRA_CA_CERTS: '/ca.pem' };
  writeFileSync(state, JSON.stringify({ saved: { NO_PROXY: 'corp', ANTHROPIC_BASE_URL: 'https://gw' }, routed, addedModel: 'fable' }));
  writeFileSync(settings, JSON.stringify({ advisorModel: 'fable', env: { ...routed, NODE_EXTRA_CA_CERTS: '/mine.pem' } }), { mode: 0o600 });
  const result = spawnSync(process.execPath, [join(dir, 'bin/couch-skills.mjs'), 'proxy', 'disable'], { encoding: 'utf8', env: { ...process.env, HOME: home } });
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(settings, 'utf8')), { env: { NO_PROXY: 'corp', NODE_EXTRA_CA_CERTS: '/mine.pem', ANTHROPIC_BASE_URL: 'https://gw' } });
  if (process.platform !== 'win32') assert.equal(statSync(settings).mode & 0o777, 0o600);
  assert.deepEqual(JSON.parse(readFileSync(state, 'utf8')), {});
});

test('couch-skills proxy disable restores each key on its own after the user changed HTTPS_PROXY', () => {
  const dir = unpacked();
  const home = tempDir();
  assert.equal(install(dir, home, 'couch-proxy').status, 0);
  const settings = join(home, '.claude/settings.json');
  const state = join(home, '.claude/advisor-proxy/couch-proxy.json');
  mkdirSync(join(home, '.claude/advisor-proxy'), { recursive: true });
  const routed = { HTTPS_PROXY: 'http://127.0.0.1:8789', NO_PROXY: 'localhost,127.0.0.1,::1', NODE_EXTRA_CA_CERTS: '/ca.pem' };
  writeFileSync(state, JSON.stringify({ saved: { ANTHROPIC_BASE_URL: 'https://gw' }, routed, addedModel: 'fable' }));
  writeFileSync(settings, JSON.stringify({ advisorModel: 'fable', env: { ...routed, HTTPS_PROXY: 'http://corp:3128' } }));
  const result = spawnSync(process.execPath, [join(dir, 'bin/couch-skills.mjs'), 'proxy', 'disable'], { encoding: 'utf8', env: { ...process.env, HOME: home } });
  assert.equal(result.status, 0, result.stderr);
  assert.deepEqual(JSON.parse(readFileSync(settings, 'utf8')), { env: { HTTPS_PROXY: 'http://corp:3128', ANTHROPIC_BASE_URL: 'https://gw' } });
});

test('a later install keeps the skills that are already linked', () => {
  const dir = unpacked();
  const home = tempDir();
  for (const skill of ['couch-handover', 'couch-toss']) addBinary(dir, skill);
  for (const skill of ['couch-handover', 'couch-toss', 'couch-prose']) {
    const result = install(dir, home, skill);
    assert.equal(result.status, 0, result.stderr);
  }
  for (const skill of ['couch-handover', 'couch-toss']) assert.equal(binaryOutput(home, skill), `${skill}\n`);
});

test('couch-toss installs alone and an update keeps its state and settings', () => {
  const dir = unpacked();
  const home = tempDir();
  const state = join(home, '.claude/couch-toss/terms.json');
  const settings = join(home, '.claude/settings.json');
  mkdirSync(join(home, '.claude/couch-toss'), { recursive: true });
  writeFileSync(state, 'accepted');
  writeFileSync(settings, '{}');
  for (const output of ['old', 'new']) {
    addBinary(dir, 'couch-toss', output);
    const result = install(dir, home, 'couch-toss');
    assert.equal(result.status, 0, result.stderr);
    assert.equal(binaryOutput(home, 'couch-toss'), `${output}\n`);
  }
  assert.ok(existsSync(join(home, '.claude/skills/couch-toss/SKILL.md')));
  assert.ok(!existsSync(join(home, '.claude/skills/couch-handover')));
  assert.deepEqual(readdirSync(join(home, '.claude/couch-toss')), ['terms.json']);
  assert.equal(readFileSync(state, 'utf8'), 'accepted');
  assert.equal(readFileSync(settings, 'utf8'), '{}');
});

test('install without names links every skill', () => {
  const dir = unpacked();
  const home = tempDir();
  for (const skill of ['couch-handover', 'couch-toss']) addBinary(dir, skill);
  const npm = join(tempDir(), 'npm.mjs');
  writeFileSync(npm, `import { mkdirSync, writeFileSync } from 'node:fs';
const dir = process.argv[3] + '/node_modules/playwright-core';
mkdirSync(dir, { recursive: true });
writeFileSync(dir + '/cli.js', '');
`);
  const result = spawnSync(process.execPath, [join(dir, 'bin/couch-skills.mjs'), 'install'], { encoding: 'utf8', env: { ...process.env, HOME: home, npm_execpath: npm } });
  assert.equal(result.status, 0, result.stderr);
  const skills = ['couch-handover', 'couch-prose', 'couch-proxy', 'couch-report', 'couch-review', 'couch-toss'];
  assert.deepEqual(readdirSync(join(home, '.claude/skills')).sort(), skills);
  for (const skill of skills) assert.ok(existsSync(join(home, '.claude/skills', skill, 'SKILL.md')), skill);
  for (const skill of ['couch-handover', 'couch-toss']) assert.equal(binaryOutput(home, skill), `${skill}\n`);
});

test('install changes nothing when a skill of the same name exists', () => {
  const dir = unpacked();
  const home = tempDir();
  const elsewhere = tempDir();
  mkdirSync(join(home, '.claude/skills'), { recursive: true });
  symlinkSync(elsewhere, join(home, '.claude/skills/couch-review'));
  const result = install(dir, home, 'couch-prose', 'couch-review');
  assert.equal(result.status, 1);
  assert.match(result.stderr, /skills\/couch-review/);
  assert.equal(readlinkSync(join(home, '.claude/skills/couch-review')), elsewhere);
  assert.ok(!existsSync(join(home, '.claude/couch-skills')));
  assert.equal(lstatSync(join(home, '.claude/skills/couch-prose'), { throwIfNoEntry: false }), undefined);
});

test('install reports a missing binary package and an unknown skill', () => {
  const dir = unpacked();
  const home = tempDir();
  for (const skill of ['couch-handover', 'couch-toss']) {
    const missing = install(dir, home, skill);
    assert.equal(missing.status, 1);
    assert.match(missing.stderr, new RegExp(`${skill}-${platform}`));
  }
  assert.ok(!existsSync(join(home, '.claude/skills')));
  addBinary(dir, 'couch-handover');
  for (const skill of ['couch-handover', 'couch-prose']) assert.equal(install(dir, home, skill).status, 0);
  assert.equal(install(dir, home, 'couch-unknown').status, 1);
});
