import { spawnSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { mkdtempSync, realpathSync } from 'node:fs';
import { tmpdir } from 'node:os';
import { join } from 'node:path';

export function lineCount(text) {
  return text ? text.split('\n').length - (text.endsWith('\n') ? 1 : 0) : 0;
}

export function exec(program, args, { cwd, env, input = '' } = {}) {
  const started = process.hrtime.bigint();
  const run = spawnSync(program, args, { cwd, env, input, encoding: 'utf8', maxBuffer: 1 << 28 });
  const ms = Number(process.hrtime.bigint() - started) / 1e6;
  const stdout = run.stdout ?? '';
  const stderr = run.stderr ?? '';
  return { status: run.status, started: !run.error, stdout, ms, bytes: Buffer.byteLength(stdout) + Buffer.byteLength(stderr), lines: lineCount(stdout) + lineCount(stderr) };
}

export const digest = (text) => createHash('sha256').update(text).digest('hex').slice(0, 12);

export function tally(results) {
  return {
    calls: results.length,
    bytes: results.reduce((sum, run) => sum + run.bytes, 0),
    lines: results.reduce((sum, run) => sum + run.lines, 0),
    status: results.at(-1).status,
    ms: Math.round(results.reduce((sum, run) => sum + (run.ms ?? 0), 0)),
  };
}

export function scratch(t, prefix) {
  const dir = realpathSync(mkdtempSync(join(tmpdir(), prefix)));
  t.cleanup.push(dir);
  return dir;
}
