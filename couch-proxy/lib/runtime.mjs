import { spawnSync } from 'node:child_process';
import { existsSync } from 'node:fs';
import { delimiter, join } from 'node:path';
import { OS, env } from './config.mjs';

export class CliError extends Error {}
export const fail = (message) => { throw new CliError(message); };
export const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
export const stamp = () => new Date().toISOString().replace(/[-:]/g, '').replace('T', '-').slice(0, 15);

export function run(cmd, args, options = {}) {
  const result = spawnSync(cmd, args, { encoding: 'utf8', windowsHide: true, ...options });
  return { ok: result.status === 0, status: result.status, out: (result.stdout ?? '').trim(), err: (result.stderr ?? '').trim() };
}

export function must(cmd, args, what) {
  const result = run(cmd, args);
  if (!result.ok) fail(`${what} failed: ${[cmd, ...args].join(' ')}\n${result.err || result.out}`);
  return result.out;
}

export function which(name, extra = []) {
  // Node 24 refuses to spawn .cmd files without a shell, so only executables count.
  const names = OS === 'win32' ? [`${name}.exe`] : [name];
  for (const dir of [...(env.PATH ?? '').split(delimiter), ...extra]) {
    for (const file of names) if (dir && existsSync(join(dir, file))) return join(dir, file);
  }
  return null;
}
