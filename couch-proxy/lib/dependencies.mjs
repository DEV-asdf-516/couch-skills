import { spawnSync } from 'node:child_process';
import net from 'node:net';
import { join } from 'node:path';
import { HOME, OS } from './config.mjs';
import { fail, run, which } from './runtime.mjs';

export function findPython() {
  const candidates = OS === 'win32' ? [['py', '-3'], ['python'], ['python3']] : [['python3'], ['python']];
  for (const [cmd, ...pre] of candidates) {
    // The Windows Store stub named python exits non-zero, so running it is the only reliable check.
    const result = run(cmd, [...pre, '-c', 'import sys; assert sys.version_info >= (3, 8); print(sys.executable)']);
    if (result.ok && result.out) return result.out;
  }
  const hint = { darwin: "run 'xcode-select --install' or install Python from python.org", linux: 'install python3 with your package manager', win32: 'install Python from python.org and tick "Add python.exe to PATH"' }[OS];
  return fail(`Python 3.8 or later was not found. ${hint}, then run setup again. Nothing was changed.`);
}

export function findMitmdump() {
  const extra = [join(HOME, '.local', 'bin'), ...(OS === 'darwin' ? ['/opt/homebrew/bin', '/usr/local/bin'] : [])];
  const found = which('mitmdump', extra);
  if (found) return found;
  const installers = [
    OS === 'darwin' && ['brew', ['install', 'mitmproxy']],
    ['pipx', ['install', 'mitmproxy']],
    ['uv', ['tool', 'install', 'mitmproxy']],
  ].filter(Boolean);
  for (const [tool, args] of installers) {
    const bin = which(tool, extra);
    if (!bin) continue;
    console.error(`installing mitmproxy: ${tool} ${args.join(' ')}`);
    if (spawnSync(bin, args, { stdio: ['ignore', 2, 2] }).status !== 0) fail(`${tool} could not install mitmproxy. Nothing else was changed.`);
    const brewBin = tool === 'brew' ? [join(run(bin, ['--prefix']).out, 'bin')] : [];
    const installed = which('mitmdump', [...extra, ...brewBin]);
    if (installed) return installed;
  }
  return fail('mitmdump was not found and neither Homebrew (macOS), pipx nor uv is available to install it. Install mitmproxy from https://mitmproxy.org so that mitmdump is on PATH, then run setup again. Nothing was changed.');
}

export function portFree(port) {
  return new Promise((done) => {
    const server = net.createServer();
    server.once('error', () => done(false));
    server.listen(port, '127.0.0.1', () => server.close(() => done(true)));
  });
}
