import { existsSync, readFileSync, writeFileSync } from 'node:fs';
import { STATE } from './config.mjs';
import { fail } from './runtime.mjs';

export function readState() {
  if (!existsSync(STATE)) fail(`not set up yet. Run: couch-proxy setup`);
  return JSON.parse(readFileSync(STATE, 'utf8'));
}

export const writeState = (state) => writeFileSync(STATE, `${JSON.stringify(state, null, 2)}\n`);

// Ownership needs the executables recorded in couch-proxy.json; without that record no definition counts as ours.
export const recorded = () => (existsSync(STATE) ? readState() : null);
