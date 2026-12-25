import { join } from 'node:path';
import { DIR, NAME, OS } from './config.mjs';
import { fail } from './runtime.mjs';
import { recorded } from './state.mjs';
import { launchd } from './services/launchd.mjs';
import { systemd } from './services/systemd.mjs';
import { taskScheduler } from './services/windows.mjs';

export function checkOwnership(svc, what) {
  if (svc.owners(recorded()).includes('foreign')) fail(`a service named ${NAME} exists but does not run exactly the commands recorded in ${join(DIR, 'couch-proxy.json')}, so couch-proxy cannot tell that it created it. Pick another name with COUCH_PROXY_LABEL, or remove that service yourself. ${what}`);
}

export function services() {
  if (OS === 'darwin') return launchd();
  if (OS === 'linux') return systemd();
  if (OS === 'win32') return taskScheduler();
  return fail(`couch-proxy supports macOS, Linux and Windows, not ${OS}`);
}
