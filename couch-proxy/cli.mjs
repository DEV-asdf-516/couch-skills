#!/usr/bin/env node
// Caps the advisor server tool through a local proxy that Claude Code reaches via HTTPS_PROXY.
// ANTHROPIC_BASE_URL stays first-party, otherwise Claude Code turns Remote Control off.
import { spawnSync } from 'node:child_process';
import { existsSync, mkdirSync, readFileSync, rmSync } from 'node:fs';
import { join } from 'node:path';
import { BACKUP, DIR, HEALTH, HERE, LOG, MITM_URL, SETTINGS, STATE, USAGE, env } from './lib/config.mjs';
import { findPython } from './lib/dependencies.mjs';
import { CliError, fail } from './lib/runtime.mjs';
import { readState } from './lib/state.mjs';
import { checkSettings, readSettings, routeOff, routeOn } from './lib/settings.mjs';
import { setup } from './lib/setup.mjs';
import { checkOwnership, services } from './lib/services.mjs';
import { httpGet, retry, startAndVerify } from './lib/verify.mjs';

async function main([command = 'status', ...args]) {
  switch (command) {
    case 'setup': return setup(args);
    case 'status': {
      services().status();
      const routed = readSettings().env ?? {};
      console.log(`settings HTTPS_PROXY: ${routed.HTTPS_PROXY ?? '(unset)'}`);
      console.log(`settings ANTHROPIC_BASE_URL: ${routed.ANTHROPIC_BASE_URL ?? '(unset)'}`);
      return undefined;
    }
    case 'health': return console.log(await retry(() => httpGet(HEALTH), 1, `the proxy did not answer on ${HEALTH}`));
    case 'stats': {
      // Logs can predate setup or outlive uninstall. Read them with the
      // bundled analyzer, without executing files from the log directory.
      const python = existsSync(STATE) ? readState().python : findPython();
      const result = spawnSync(python, ['-I', '-B', join(HERE, 'proxy', 'couch_stats.py'), LOG, ...args], { stdio: 'inherit', env });
      if (result.error) fail(result.error.message);
      process.exitCode = result.status ?? 1;
      return undefined;
    }
    case 'restart': {
      readState();
      await services().start();
      await retry(() => httpGet(HEALTH), 15, `the proxy did not answer on ${HEALTH}`);
      return console.log('restarted');
    }
    case 'logs': {
      const count = Number(args[0] ?? 20);
      for (const name of ['proxy.err', 'mitm.err']) {
        const file = join(DIR, name);
        if (existsSync(file)) console.log(`==> ${file} <==\n${readFileSync(file, 'utf8').split('\n').slice(-count - 1).join('\n')}`);
      }
      return undefined;
    }
    case 'enable': {
      readState();
      checkSettings();
      await startAndVerify(services());
      routeOn();
      return console.log('enabled. Restart open Claude Code sessions.');
    }
    case 'disable':
      routeOff();
      // Open sessions keep using the proxy, so the services keep running until 'stop'.
      return console.log('Open Claude Code sessions keep using the proxy until they restart. After restarting them, run: couch-proxy stop');
    case 'stop':
      services().stop();
      return console.log(`stopped. A session that still routes through ${MITM_URL} loses API access until it restarts.`);
    case 'uninstall': {
      const svc = services();
      checkOwnership(svc, 'Nothing was removed.');
      routeOff();
      // Removing the services while settings still point at them would cut every new session off from the API.
      if (readSettings().env?.HTTPS_PROXY === MITM_URL) fail(`${SETTINGS} still routes through ${MITM_URL}, so the services were kept. Remove HTTPS_PROXY (and NO_PROXY and NODE_EXTRA_CA_CERTS if setup added them) from its env, then run uninstall again.`);
      mkdirSync(BACKUP, { recursive: true });
      svc.remove();
      // Without the state file, a later setup treats this folder as a first install again.
      rmSync(STATE, { force: true });
      console.log('uninstalled: services removed. Restart open Claude Code sessions.');
      return console.log(`logs, backups and the CA key stay in ${DIR}. Delete that folder if you no longer need them.`);
    }
    case '-h': case '--help': case 'help': return console.log(USAGE);
    default:
      console.error(USAGE);
      process.exitCode = 2;
      return undefined;
  }
}

main(process.argv.slice(2)).catch((error) => {
  console.error(error instanceof CliError ? `error: ${error.message}` : error);
  process.exitCode = 1;
});
