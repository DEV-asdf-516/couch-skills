import { join } from 'node:path';
import { DIR, LOG } from '../config.mjs';

// Definitions come from the recorded port, so an install still matches its own definitions after COUCH_PROXY_PORT changes.
export const proxyEnv = (state) => ({ ADVISOR_MAX_USES: String(state.maxUses), ADVISOR_PROXY_PORT: String(state.port), ADVISOR_PROXY_LOG: LOG });
export const proxyArgs = (state) => [state.python, '-I', join(DIR, 'advisor_proxy.py')];
// The addon path goes on the command line: a non-ASCII home folder could be misread from config.yaml.
export const mitmArgs = (state) => [state.mitmdump, '-q', '--set', `confdir=${join(DIR, 'mitm')}`, '-s', join(DIR, 'mitm_addon.py')];

export const xml = (value) => String(value).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');
