import { chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { BACKUP, DIR, HERE, MITM_PORT, MITM_URL, OS, PORT, SETTINGS, STATE, USAGE } from './config.mjs';
import { fail, stamp } from './runtime.mjs';
import { readState, writeState } from './state.mjs';
import { findMitmdump, findPython, portFree } from './dependencies.mjs';
import { checkSettings, routeOn } from './settings.mjs';
import { checkOwnership, services } from './services.mjs';
import { startAndVerify } from './verify.mjs';

const PROXY_FILES = ['advisor_proxy.py', 'couch_usage.py', 'couch_stats.py', 'mitm_addon.py', 'supervise.py'];

function installFile(name) {
  const dst = join(DIR, name);
  const src = join(HERE, 'proxy', name);
  if (existsSync(dst) && !readFileSync(dst).equals(readFileSync(src))) copyFileSync(dst, join(BACKUP, `${name}.${stamp()}`));
  copyFileSync(src, dst);
}

const yamlQuote = (value) => `'${String(value).replaceAll("'", "''")}'`;

function writeMitmConfig() {
  // Options live in mitmproxy's own config file so no service manager has to quote a regex.
  writeFileSync(join(DIR, 'mitm', 'config.yaml'), [
    'listen_host: 127.0.0.1',
    `listen_port: ${MITM_PORT}`,
    'allow_hosts:',
    `  - ${yamlQuote('^api\\.anthropic\\.com(:443)?$')}`,
    '',
  ].join('\n'));
}

export async function setup(args) {
  let maxUses = 1;
  let model = 'fable';
  for (let i = 0; i < args.length; i += 2) {
    if (args[i] === '--max-uses') maxUses = args[i + 1];
    else if (args[i] === '--advisor-model') model = args[i + 1];
    else fail(`unknown option ${args[i]}\n${USAGE}`);
  }
  if (!/^\d+$/.test(String(maxUses))) fail('--max-uses takes a whole number');

  const svc = services();
  svc.preflight();
  const fresh = !existsSync(STATE);
  checkOwnership(svc, 'Nothing was changed.');
  const python = findPython();
  const mitmdump = findMitmdump();
  if (!svc.present()) {
    for (const port of [PORT, MITM_PORT]) {
      if (!(await portFree(port))) fail(`port ${port} is already in use. Stop that program, or pick other ports with COUCH_PROXY_PORT and COUCH_PROXY_MITM_PORT. Nothing was changed.`);
    }
  }
  checkSettings();

  // The service definitions are kept byte for byte, so a rollback restores their old ports and paths too.
  const managedFiles = [SETTINGS, STATE, join(DIR, 'mitm', 'config.yaml'), ...PROXY_FILES.map((name) => join(DIR, name)), ...svc.definitionFiles()];
  const before = new Map(managedFiles.map((file) => [file, existsSync(file) ? readFileSync(file) : null]));
  const runtime = fresh ? null : svc.runtime();
  const state = { ...(fresh ? {} : readState()), python, mitmdump, maxUses: Number(maxUses), port: PORT, mitmPort: MITM_PORT };
  const restoreFiles = (files) => {
    for (const file of files) {
      const data = before.get(file);
      if (data === null) rmSync(file, { force: true });
      else writeFileSync(file, data);
    }
  };
  try {
    mkdirSync(join(DIR, 'mitm'), { recursive: true });
    mkdirSync(BACKUP, { recursive: true });
    if (OS !== 'win32') { chmodSync(DIR, 0o700); chmodSync(join(DIR, 'mitm'), 0o700); }
    for (const name of PROXY_FILES.filter((name) => OS === 'win32' || name !== 'supervise.py')) installFile(name);
    writeMitmConfig();
    // install records what it registers (the Windows runner) in state, so state is written after it.
    svc.install(state);
    writeState(state);
    await startAndVerify(svc);
    routeOn(model);
  } catch (error) {
    // A first setup that fails leaves no services behind; a repeated setup puts back the install it started from,
    // including whether each service was running or enabled. settings.json goes back in both cases.
    if (fresh) {
      svc.remove();
      rmSync(STATE, { force: true });
      restoreFiles([SETTINGS]);
      throw error;
    }
    restoreFiles(managedFiles);
    try {
      svc.reload();
      await svc.restoreRuntime(runtime);
      console.error('setup failed, so the previous install was put back as it was.');
    } catch (restoreError) {
      console.error(`setup failed, and restarting the previous install failed too: ${restoreError.message}`);
    }
    throw error;
  }

  console.log(`settings: ${SETTINGS} routes Claude Code through ${MITM_URL} (advisor max_uses=${maxUses} per request)`);
  console.log('done. Restart open Claude Code sessions; new sessions use the proxy.');
}
