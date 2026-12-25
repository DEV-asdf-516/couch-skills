import { randomUUID } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import http from 'node:http';
import https from 'node:https';
import { join } from 'node:path';
import tls from 'node:tls';
import { CA, DIR, HEALTH, LOG, MITM_PORT, MITM_URL } from './config.mjs';
import { fail, sleep } from './runtime.mjs';

export function httpGet(url) {
  return new Promise((done, reject) => {
    http.get(url, { timeout: 3000 }, (res) => {
      let body = '';
      res.on('data', (chunk) => { body += chunk; });
      res.on('end', () => (res.statusCode === 200 ? done(body) : reject(new Error(`HTTP ${res.statusCode}`))));
    }).on('error', reject).on('timeout', function onTimeout() { this.destroy(new Error('timeout')); });
  });
}

export async function retry(action, tries, what) {
  let last;
  for (let i = 0; i < tries; i += 1) {
    try { return await action(); } catch (error) { last = error; await sleep(1000); }
  }
  return fail(`${what} (${last?.message})`);
}

function postThroughMitm(probe) {
  return new Promise((done, reject) => {
    const connect = http.request({ host: '127.0.0.1', port: MITM_PORT, method: 'CONNECT', path: 'api.anthropic.com:443', timeout: 20000 });
    connect.on('connect', (res, socket) => {
      if (res.statusCode !== 200) return reject(new Error(`CONNECT answered ${res.statusCode}`));
      const req = https.request({
        host: 'api.anthropic.com', path: '/v1/messages', method: 'POST', timeout: 20000,
        headers: { 'content-type': 'application/json', 'content-length': 2, 'x-couch-proxy-probe': probe },
        createConnection: () => tls.connect({ socket, servername: 'api.anthropic.com', ca: readFileSync(CA) }),
      }, (resp) => { resp.resume(); resp.on('end', () => done(resp.statusCode)); });
      req.on('error', reject).on('timeout', () => req.destroy(new Error('timeout')));
      return req.end('{}');
    });
    connect.on('error', reject).on('timeout', () => connect.destroy(new Error('timeout')));
    connect.end();
  });
}

// advisor_proxy.py logs the probe header, so verification matches this exact request. The rotated file counts too, because the probe can rotate the log.
const probeLogged = (probe) => [LOG, `${LOG}.1`].some((file) => existsSync(file) && readFileSync(file, 'utf8').split('\n').slice(-50).some((line) => {
  try {
    const record = JSON.parse(line);
    // status is set only once upstream answered, so a proxy-made 502 does not count.
    return record.probe === probe && typeof record.status === 'number';
  } catch {
    return false;
  }
}));

export async function startAndVerify(svc) {
  await svc.start();
  await retry(() => httpGet(HEALTH), 15, `the proxy did not answer on ${HEALTH}. See ${join(DIR, 'proxy.err')}`);
  for (let i = 0; i < 30 && !existsSync(CA); i += 1) await sleep(500);
  if (!existsSync(CA)) fail(`mitmdump did not create its CA at ${CA}. See ${join(DIR, 'mitm.err')}`);
  const probe = randomUUID();
  const code = await retry(() => postThroughMitm(probe), 10, `no answer through ${MITM_URL}. See ${join(DIR, 'mitm.err')}`);
  for (let i = 0; i < 30 && !probeLogged(probe); i += 1) await sleep(100);
  if (!probeLogged(probe)) fail(`api.anthropic.com answered ${code} but the request did not pass the proxy. See ${join(DIR, 'mitm.err')}`);
  console.log(`route ok: mitmdump -> proxy -> api.anthropic.com (HTTP ${code} without a key, as expected)`);
}
