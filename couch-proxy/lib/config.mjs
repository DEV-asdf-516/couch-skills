import { homedir } from 'node:os';
import { join } from 'node:path';
import { fileURLToPath } from 'node:url';

export const HERE = fileURLToPath(new URL('../', import.meta.url));
export const HOME = homedir();
export const OS = process.platform;
export const env = process.env;
export const DIR = env.COUCH_PROXY_DIR ?? join(HOME, '.claude', 'advisor-proxy');
export const SETTINGS = env.COUCH_PROXY_SETTINGS ?? join(HOME, '.claude', 'settings.json');
export const NAME = env.COUCH_PROXY_LABEL ?? 'com.couch-skills.advisor';
export const PORT = Number(env.COUCH_PROXY_PORT ?? 8788);
export const MITM_PORT = Number(env.COUCH_PROXY_MITM_PORT ?? 8789);
export const CA = join(DIR, 'mitm', 'mitmproxy-ca-cert.pem');
export const LOG = join(DIR, 'advisor-proxy.jsonl');
export const STATE = join(DIR, 'couch-proxy.json');
export const BACKUP = join(DIR, 'backup');
export const MITM_URL = `http://127.0.0.1:${MITM_PORT}`;
export const HEALTH = `http://127.0.0.1:${PORT}/__advisor_proxy/health`;

export const USAGE = 'usage: couch-proxy setup [--max-uses N] [--advisor-model NAME] | status | health | stats [--days N] [--weekly] | restart | logs [N] | enable | disable | stop | uninstall';
