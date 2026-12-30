import assert from 'node:assert/strict';
import { spawnSync } from 'node:child_process';
import { mkdirSync, mkdtempSync, readFileSync, realpathSync, writeFileSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';
import { test } from 'node:test';
import { fileURLToPath } from 'node:url';

const root = fileURLToPath(new URL('..', import.meta.url));
const home = mkdtempSync(join(tmpdir(), 'couch-report-home-'));
const env = { ...process.env, COUCH_REPORT_HOME: home };
const OUTPUT = '정산 배치 처리 성능 분석.html';

function cli(...args) {
  const run = spawnSync(process.execPath, [join(root, 'scripts/cli.mjs'), ...args], { encoding: 'utf8', env });
  return run.status;
}

function hook(name, input, extraEnv = {}) {
  const run = spawnSync(process.execPath, [join(root, 'hooks', `${name}.mjs`)], { input: JSON.stringify(input), encoding: 'utf8', env: { ...env, ...extraEnv } });
  return { code: run.status, stdout: run.stdout, json: run.stdout ? JSON.parse(run.stdout) : null };
}

function registeredWorkspace({ exported }) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), 'couch-report-hook-ws-')));
  assert.equal(cli('init', dir), 0);
  writeFileSync(join(dir, 'report.json'), readFileSync(join(root, 'tests/fixtures/perf.json')));
  assert.equal(cli('freeze', join(dir, 'report.json')), 0);
  if (exported) assert.equal(cli('export', join(dir, 'report.json')), 0);
  return dir;
}

const valid = registeredWorkspace({ exported: true });
const pending = registeredWorkspace({ exported: false });
mkdirSync(join(pending, 'out'), { recursive: true });
writeFileSync(join(pending, 'out', OUTPUT), '<!doctype html><title>draft</title>');
const outside = join(mkdtempSync(join(tmpdir(), 'couch-report-outside-')), 'page.html');
writeFileSync(outside, '<!doctype html><title>other page</title>');

const publish = (path) => ({ tool_name: 'mcp__claude-artifacts__publish_files', tool_input: { files: [{ path }] }, cwd: tmpdir(), session_id: 's-hook' });
const denied = (result) => result.code === 0 && result.json?.hookSpecificOutput?.permissionDecision === 'deny';
const allowed = (result) => result.code === 0 && result.stdout === '';

test('PreToolUse allows the valid export and outside paths and denies unexported or altered content', () => {
  assert.ok(allowed(hook('pre-tool-use', publish(join(valid, 'out', OUTPUT)))));
  assert.ok(allowed(hook('pre-tool-use', publish(outside))));
  assert.ok(allowed(hook('pre-tool-use', { tool_name: 'SendUserFile', tool_input: { files: [join('out', OUTPUT)] }, cwd: valid })));
  const unexported = hook('pre-tool-use', publish(join(pending, 'out', OUTPUT)));
  assert.ok(denied(unexported), unexported.stdout);
  assert.match(unexported.json.hookSpecificOutput.permissionDecisionReason, /export/);
  assert.ok(denied(hook('pre-tool-use', publish(join(pending, 'report.json')))));
  const html = readFileSync(join(valid, 'out', OUTPUT), 'utf8');
  const version = (content) => ({ tool_name: 'mcp__claude-artifacts__publish_version', tool_input: { content }, cwd: tmpdir() });
  assert.ok(allowed(hook('pre-tool-use', version(html))));
  assert.ok(denied(hook('pre-tool-use', version(html.replace('</main>', '<p>추가</p></main>')))));
  assert.ok(allowed(hook('pre-tool-use', version('<!doctype html><p>other page</p>'))));
});

test('a recorded slug cannot be edited after a couch-report publish', () => {
  const response = { content: [{ type: 'text', text: JSON.stringify({ slug: 'report-q1x', url: 'https://example.invalid/report-q1x' }) }] };
  assert.equal(hook('post-tool-use', { ...publish(join(valid, 'out', OUTPUT)), tool_response: response }).code, 0);
  assert.equal(JSON.parse(readFileSync(join(home, 'registry.json'), 'utf8')).slugs['report-q1x'], valid);
  const edit = hook('pre-tool-use', { tool_name: 'mcp__claude-artifacts__edit_version', tool_input: { slug: 'report-q1x', content: 'x' }, cwd: tmpdir() });
  assert.ok(denied(edit));
  assert.ok(allowed(hook('pre-tool-use', { tool_name: 'mcp__claude-artifacts__edit_version', tool_input: { slug: 'other-page', content: 'x' }, cwd: tmpdir() })));
});

test('a nested workspace checks its own export even if the outer report is incomplete', () => {
  const child = join(pending, "reviewer's report");
  const file = join(child, 'report.json');
  assert.equal(cli('init', child), 0);
  const draft = { tool_name: 'SendUserFile', tool_input: { files: [join(child, 'out', OUTPUT)] }, cwd: child };
  const blocked = hook('pre-tool-use', draft);
  assert.ok(denied(blocked));
  assert.match(blocked.json.hookSpecificOutput.permissionDecisionReason, /SendUserFile/);
  writeFileSync(file, readFileSync(join(root, 'tests/fixtures/perf.json')));
  assert.equal(cli('freeze', file), 0);
  assert.equal(cli('export', file), 0);
  assert.ok(allowed(hook('pre-tool-use', draft)));
  assert.ok(denied(hook('pre-tool-use', publish(join(pending, 'out', OUTPUT)))));
});

test('an internal error and a passed deadline deny', () => {
  assert.ok(denied(hook('pre-tool-use', publish(outside), { COUCH_REPORT_FAULT: 'throw' })));
  const started = Date.now();
  const late = hook('pre-tool-use', publish(outside), { COUCH_REPORT_FAULT: 'hang' });
  assert.ok(denied(late), late.stdout);
  assert.match(late.json.hookSpecificOutput.permissionDecisionReason, /deadline/);
  assert.ok(Date.now() - started < 25000);
  const stop = hook('stop', { session_id: 's-x', stop_hook_active: false }, { COUCH_REPORT_FAULT: 'throw' });
  assert.equal(stop.json.decision, 'block');
});

test('Stop blocks once per fingerprint, stops after two blocks, and publish stays denied', () => {
  const session = 's-stop';
  assert.equal(hook('post-tool-use', { tool_name: 'Write', tool_input: { file_path: join(pending, 'report.json') }, cwd: pending, session_id: session }).code, 0);
  const entry = JSON.parse(readFileSync(join(home, 'registry.json'), 'utf8')).workspaces[pending];
  assert.deepEqual(entry, { sessions: [session], stale: true });
  const stop = (active) => hook('stop', { session_id: session, stop_hook_active: active });
  const first = stop(false);
  assert.equal(first.json.decision, 'block');
  assert.ok(first.json.reason.includes(pending));
  assert.ok(Buffer.byteLength(first.stdout) <= 4096);
  assert.equal(stop(true).stdout, '');
  assert.equal(stop(false).json.decision, 'block');
  assert.equal(stop(false).stdout, '');
  assert.equal(hook('stop', { session_id: 's-other', stop_hook_active: false }).stdout, '');
  assert.ok(denied(hook('pre-tool-use', publish(join(pending, 'out', OUTPUT)))));
});
