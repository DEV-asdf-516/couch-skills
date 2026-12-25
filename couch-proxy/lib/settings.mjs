import { chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, renameSync, statSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { BACKUP, CA, MITM_URL, SETTINGS, STATE } from './config.mjs';
import { fail, stamp } from './runtime.mjs';
import { readState, writeState } from './state.mjs';

const ROUTE_KEYS = ['HTTPS_PROXY', 'NO_PROXY', 'NODE_EXTRA_CA_CERTS'];
const SAVED_KEYS = [...ROUTE_KEYS, 'ANTHROPIC_BASE_URL'];

export function readSettings() {
  return existsSync(SETTINGS) ? JSON.parse(readFileSync(SETTINGS, 'utf8')) : {};
}

export function checkSettings() {
  const current = readSettings().env?.HTTPS_PROXY;
  if (current && current !== MITM_URL) fail(`${SETTINGS} already sets HTTPS_PROXY=${current}. Remove it first if this proxy should replace it. Nothing was changed.`);
}

function writeSettings(data) {
  if (existsSync(SETTINGS)) {
    mkdirSync(BACKUP, { recursive: true });
    copyFileSync(SETTINGS, join(BACKUP, `settings.json.${stamp()}`));
  }
  // settings.json can hold API keys, so the replacement keeps the old mode and a new file starts private.
  const mode = existsSync(SETTINGS) ? statSync(SETTINGS).mode & 0o777 : 0o600;
  mkdirSync(dirname(SETTINGS), { recursive: true });
  const tmp = `${SETTINGS}.couch-proxy-tmp`;
  writeFileSync(tmp, `${JSON.stringify(data, null, 2)}\n`, { mode });
  chmodSync(tmp, mode);
  renameSync(tmp, SETTINGS);
}

export function routeOn(model) {
  checkSettings();
  const state = readState();
  const data = readSettings();
  const routed = { ...(data.env ?? {}) };
  // The values from before the first route are kept so that disable and uninstall can put them back.
  if (routed.HTTPS_PROXY !== MITM_URL) {
    state.saved = Object.fromEntries(SAVED_KEYS.filter((key) => key in routed).map((key) => [key, routed[key]]));
    state.addedModel = null;
  }
  // A base URL the user added while routed replaces the one saved before, so disable puts back the newer one.
  if (routed.HTTPS_PROXY === MITM_URL && 'ANTHROPIC_BASE_URL' in routed) state.saved = { ...state.saved, ANTHROPIC_BASE_URL: routed.ANTHROPIC_BASE_URL };
  const saved = state.saved ?? {};
  const base = routed.ANTHROPIC_BASE_URL;
  delete routed.ANTHROPIC_BASE_URL;
  if (base && base.replace(/\/$/, '') !== 'https://api.anthropic.com') console.error(`note: removed ANTHROPIC_BASE_URL=${base}; only api.anthropic.com is routed through the proxy. disable and uninstall put it back`);
  const noProxy = [...new Set([...String(saved.NO_PROXY ?? '').split(','), 'localhost', '127.0.0.1', '::1'].map((host) => host.trim()).filter(Boolean))].join(',');
  const previous = routed.HTTPS_PROXY === MITM_URL ? state.routed : null;
  // On a repeated setup, a key the user changed after the last route is theirs and is not managed any more.
  const managed = Object.entries({ HTTPS_PROXY: MITM_URL, NO_PROXY: noProxy, NODE_EXTRA_CA_CERTS: CA })
    .filter(([key]) => key === 'HTTPS_PROXY' || !previous || !(key in routed) || routed[key] === previous[key]);
  state.routed = Object.fromEntries(managed);
  data.env = { ...routed, ...state.routed };
  if (model && !('advisorModel' in data)) {
    data.advisorModel = model;
    state.addedModel = model;
  }
  writeState(state);
  writeSettings(data);
}

export function routeOff() {
  const data = readSettings();
  const current = data.env?.HTTPS_PROXY;
  const state = existsSync(STATE) ? readState() : {};
  if (!state.routed) {
    // Without the record of what setup changed, no key can be told apart from the user's own.
    console.log(current === MITM_URL
      ? `settings: ${SETTINGS} routes through ${MITM_URL}, but ${STATE} has no record of what setup changed; left unchanged. Remove HTTPS_PROXY, NO_PROXY and NODE_EXTRA_CA_CERTS from env yourself if they are no longer needed`
      : `settings: HTTPS_PROXY in ${SETTINGS} is ${current ?? '(unset)'}, not this proxy; left unchanged`);
    return;
  }
  data.env ??= {};
  const saved = state.saved ?? {};
  for (const key of ROUTE_KEYS) {
    // Each key is restored on its own; one the user changed after setup is theirs now and stays as it is.
    if (!(key in state.routed) || data.env[key] !== state.routed[key]) continue;
    if (key in saved) data.env[key] = saved[key];
    else delete data.env[key];
  }
  if ('ANTHROPIC_BASE_URL' in saved && !('ANTHROPIC_BASE_URL' in data.env)) data.env.ANTHROPIC_BASE_URL = saved.ANTHROPIC_BASE_URL;
  if (!Object.keys(data.env).length) delete data.env;
  if (state.addedModel && data.advisorModel === state.addedModel) delete data.advisorModel;
  writeSettings(data);
  delete state.saved;
  delete state.routed;
  delete state.addedModel;
  writeState(state);
  console.log(`settings: removed the proxy route from ${SETTINGS}`);
}
