#!/usr/bin/env node
// Caps the advisor server tool through a local proxy that Claude Code reaches via HTTPS_PROXY.
// ANTHROPIC_BASE_URL stays first-party, otherwise Claude Code turns Remote Control off.
import { spawnSync } from 'node:child_process';
import { chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, writeFileSync } from 'node:fs';
import http from 'node:http';
import https from 'node:https';
import net from 'node:net';
import { homedir } from 'node:os';
import { delimiter, dirname, join } from 'node:path';
import tls from 'node:tls';
import { fileURLToPath } from 'node:url';

const HERE = dirname(fileURLToPath(import.meta.url));
const HOME = homedir();
const OS = process.platform;
const env = process.env;
const DIR = env.COUCH_PROXY_DIR ?? join(HOME, '.claude', 'advisor-proxy');
const SETTINGS = env.COUCH_PROXY_SETTINGS ?? join(HOME, '.claude', 'settings.json');
const NAME = env.COUCH_PROXY_LABEL ?? 'com.couch-skills.advisor';
const PORT = Number(env.COUCH_PROXY_PORT ?? 8788);
const MITM_PORT = Number(env.COUCH_PROXY_MITM_PORT ?? 8789);
const CA = join(DIR, 'mitm', 'mitmproxy-ca-cert.pem');
const LOG = join(DIR, 'advisor-proxy.jsonl');
const STATE = join(DIR, 'couch-proxy.json');
const BACKUP = join(DIR, 'backup');
const MITM_URL = `http://127.0.0.1:${MITM_PORT}`;
const HEALTH = `http://127.0.0.1:${PORT}/__advisor_proxy/health`;
const ROUTE_KEYS = ['HTTPS_PROXY', 'NO_PROXY', 'NODE_EXTRA_CA_CERTS'];
const USAGE = 'usage: couch-proxy setup [--max-uses N] [--advisor-model NAME] | status | health | stats [--days N] [--weekly] | restart | logs [N] | enable | disable | stop | uninstall';

class CliError extends Error {}
const fail = (message) => { throw new CliError(message); };
const sleep = (ms) => new Promise((done) => setTimeout(done, ms));
const stamp = () => new Date().toISOString().replace(/[-:]/g, '').replace('T', '-').slice(0, 15);

function run(cmd, args, options = {}) {
  const result = spawnSync(cmd, args, { encoding: 'utf8', windowsHide: true, ...options });
  return { ok: result.status === 0, status: result.status, out: (result.stdout ?? '').trim(), err: (result.stderr ?? '').trim() };
}

function must(cmd, args, what) {
  const result = run(cmd, args);
  if (!result.ok) fail(`${what} failed: ${[cmd, ...args].join(' ')}\n${result.err || result.out}`);
  return result.out;
}

function which(name, extra = []) {
  // Node 24 refuses to spawn .cmd files without a shell, so only executables count.
  const names = OS === 'win32' ? [`${name}.exe`] : [name];
  for (const dir of [...(env.PATH ?? '').split(delimiter), ...extra]) {
    for (const file of names) if (dir && existsSync(join(dir, file))) return join(dir, file);
  }
  return null;
}

function readState() {
  if (!existsSync(STATE)) fail(`not set up yet. Run: couch-proxy setup`);
  return JSON.parse(readFileSync(STATE, 'utf8'));
}

// --- dependencies

function findPython() {
  const candidates = OS === 'win32' ? [['py', '-3'], ['python'], ['python3']] : [['python3'], ['python']];
  for (const [cmd, ...pre] of candidates) {
    // The Windows Store stub named python exits non-zero, so running it is the only reliable check.
    const result = run(cmd, [...pre, '-c', 'import sys; assert sys.version_info >= (3, 8); print(sys.executable)']);
    if (result.ok && result.out) return result.out;
  }
  const hint = { darwin: "run 'xcode-select --install' or install Python from python.org", linux: 'install python3 with your package manager', win32: 'install Python from python.org and tick "Add python.exe to PATH"' }[OS];
  return fail(`Python 3.8 or later was not found. ${hint}, then run setup again. Nothing was changed.`);
}

function findMitmdump() {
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

function portFree(port) {
  return new Promise((done) => {
    const server = net.createServer();
    server.once('error', () => done(false));
    server.listen(port, '127.0.0.1', () => server.close(() => done(true)));
  });
}

// --- settings.json, edited by key so the user's other settings survive

function readSettings() {
  return existsSync(SETTINGS) ? JSON.parse(readFileSync(SETTINGS, 'utf8')) : {};
}

function checkSettings() {
  const current = readSettings().env?.HTTPS_PROXY;
  if (current && current !== MITM_URL) fail(`${SETTINGS} already sets HTTPS_PROXY=${current}. Remove it first if this proxy should replace it. Nothing was changed.`);
}

function writeSettings(data) {
  if (existsSync(SETTINGS)) {
    mkdirSync(BACKUP, { recursive: true });
    copyFileSync(SETTINGS, join(BACKUP, `settings.json.${stamp()}`));
  }
  mkdirSync(dirname(SETTINGS), { recursive: true });
  const tmp = `${SETTINGS}.couch-proxy-tmp`;
  writeFileSync(tmp, `${JSON.stringify(data, null, 2)}\n`);
  renameSync(tmp, SETTINGS);
}

function routeOn(model) {
  checkSettings();
  const data = readSettings();
  const routed = { ...(data.env ?? {}) };
  const base = routed.ANTHROPIC_BASE_URL;
  delete routed.ANTHROPIC_BASE_URL;
  if (base && base.replace(/\/$/, '') !== 'https://api.anthropic.com') console.error(`note: removed ANTHROPIC_BASE_URL=${base}; only api.anthropic.com is routed through the proxy`);
  data.env = { ...routed, HTTPS_PROXY: MITM_URL, NO_PROXY: 'localhost,127.0.0.1,::1', NODE_EXTRA_CA_CERTS: CA };
  if (model && !('advisorModel' in data)) data.advisorModel = model;
  writeSettings(data);
}

function routeOff() {
  const data = readSettings();
  const current = data.env?.HTTPS_PROXY;
  if (current !== MITM_URL) {
    console.log(`settings: HTTPS_PROXY in ${SETTINGS} is ${current ?? '(unset)'}, not this proxy; left unchanged`);
    return;
  }
  for (const key of ROUTE_KEYS) delete data.env[key];
  if (!Object.keys(data.env).length) delete data.env;
  writeSettings(data);
  console.log(`settings: removed the proxy route from ${SETTINGS}`);
}

// --- files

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

const proxyEnv = (state) => ({ ADVISOR_MAX_USES: String(state.maxUses), ADVISOR_PROXY_PORT: String(PORT), ADVISOR_PROXY_LOG: LOG });
const proxyArgs = (state) => [state.python, '-I', join(DIR, 'advisor_proxy.py')];
// The addon path goes on the command line: a non-ASCII home folder could be misread from config.yaml.
const mitmArgs = (state) => [state.mitmdump, '-q', '--set', `confdir=${join(DIR, 'mitm')}`, '-s', join(DIR, 'mitm_addon.py')];
const xml = (value) => String(value).replaceAll('&', '&amp;').replaceAll('<', '&lt;').replaceAll('>', '&gt;').replaceAll('"', '&quot;');

// --- service managers: the only per-OS code

function plist(dict) {
  const value = (v) => {
    if (typeof v === 'boolean') return v ? '<true/>' : '<false/>';
    if (typeof v === 'number') return `<integer>${v}</integer>`;
    if (Array.isArray(v)) return `<array>${v.map(value).join('')}</array>`;
    if (typeof v === 'object') return `<dict>${Object.entries(v).map(([k, x]) => `<key>${xml(k)}</key>${value(x)}`).join('')}</dict>`;
    return `<string>${xml(v)}</string>`;
  };
  return `<?xml version="1.0" encoding="UTF-8"?>\n<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">\n<plist version="1.0">${value(dict)}</plist>\n`;
}

const launchd = () => {
  const domain = `gui/${process.getuid()}`;
  const agents = join(HOME, 'Library', 'LaunchAgents');
  const jobs = [`${NAME}-proxy`, `${NAME}-mitm`];
  const file = (label) => join(agents, `${label}.plist`);
  const loaded = (label) => run('launchctl', ['print', `${domain}/${label}`]).ok;
  return {
    preflight() {},
    present: () => jobs.some(loaded),
    install(state) {
      mkdirSync(agents, { recursive: true });
      const common = { RunAtLoad: true, KeepAlive: true };
      writeFileSync(file(jobs[0]), plist({ Label: jobs[0], ProgramArguments: proxyArgs(state), EnvironmentVariables: proxyEnv(state), ...common, StandardErrorPath: join(DIR, 'proxy.err') }));
      // launchd's default of 256 open files runs out under parallel sessions.
      writeFileSync(file(jobs[1]), plist({ Label: jobs[1], ProgramArguments: mitmArgs(state), EnvironmentVariables: { ADVISOR_PROXY_PORT: String(PORT) }, SoftResourceLimits: { NumberOfFiles: 8192 }, ...common, StandardErrorPath: join(DIR, 'mitm.err'), StandardOutPath: join(DIR, 'mitm.err') }));
    },
    async start() {
      for (const label of jobs) {
        run('launchctl', ['bootout', `${domain}/${label}`]);
        for (let i = 0; i < 50 && loaded(label); i += 1) await sleep(200);
        must('launchctl', ['bootstrap', domain, file(label)], `starting ${label}`);
      }
    },
    stop() { for (const label of [...jobs].reverse()) run('launchctl', ['bootout', `${domain}/${label}`]); },
    remove() {
      this.stop();
      for (const label of jobs) if (existsSync(file(label))) renameSync(file(label), join(BACKUP, `${label}.plist.removed`));
    },
    status() {
      for (const label of jobs) {
        const info = run('launchctl', ['print', `${domain}/${label}`]);
        const lines = info.ok ? info.out.split('\n').filter((line) => /^\s*(state|pid|last exit code) =/.test(line)).map((line) => `  ${line.trim()}`) : ['  not loaded'];
        console.log(`${label}:\n${lines.join('\n')}`);
      }
    },
  };
};

const systemd = () => {
  const units = join(env.XDG_CONFIG_HOME ?? join(HOME, '.config'), 'systemd', 'user');
  const jobs = [`${NAME}-proxy.service`, `${NAME}-mitm.service`];
  const ctl = (...args) => run('systemctl', ['--user', ...args]);
  // systemd expands % specifiers and $ variables inside ExecStart and Environment.
  const quote = (v) => `"${String(v).replaceAll('\\', '\\\\').replaceAll('"', '\\"').replaceAll('%', '%%').replaceAll('$', '$$$$')}"`;
  const unit = (description, args, vars, log) => [
    '[Unit]', `Description=${description}`, '',
    '[Service]', `ExecStart=${args.map(quote).join(' ')}`,
    ...Object.entries(vars).map(([k, v]) => `Environment=${quote(`${k}=${v}`)}`),
    'Restart=always', 'RestartSec=2', 'LimitNOFILE=8192',
    `StandardOutput=append:${log}`, `StandardError=append:${log}`, '',
    '[Install]', 'WantedBy=default.target', '',
  ].join('\n');
  return {
    preflight() {
      if (!which('systemctl') || !ctl('show-environment').ok) fail('couch-proxy runs its services with systemd user units, and `systemctl --user` is not available here (common in WSL without systemd and in containers). Nothing was changed.');
    },
    present: () => jobs.some((job) => ctl('is-active', '--quiet', job).ok),
    install(state) {
      mkdirSync(units, { recursive: true });
      writeFileSync(join(units, jobs[0]), unit('couch-proxy advisor proxy', proxyArgs(state), proxyEnv(state), join(DIR, 'proxy.err')));
      writeFileSync(join(units, jobs[1]), unit('couch-proxy mitmdump', mitmArgs(state), { ADVISOR_PROXY_PORT: String(PORT) }, join(DIR, 'mitm.err')));
      must('systemctl', ['--user', 'daemon-reload'], 'systemd reload');
    },
    async start() {
      must('systemctl', ['--user', 'enable', ...jobs], 'enabling services');
      must('systemctl', ['--user', 'restart', ...jobs], 'starting services');
    },
    stop() { ctl('stop', ...jobs); },
    remove() {
      ctl('disable', '--now', ...jobs);
      for (const job of jobs) if (existsSync(join(units, job))) renameSync(join(units, job), join(BACKUP, `${job}.removed`));
      ctl('daemon-reload');
    },
    status() {
      for (const job of jobs) console.log(`${job}: ${ctl('is-active', job).out || 'inactive'}`);
    },
  };
};

const taskScheduler = () => {
  const task = NAME;
  const pidFile = join(DIR, 'supervise.pid');
  const user = `${env.USERDOMAIN ?? env.COMPUTERNAME ?? '.'}\\${env.USERNAME}`;
  const kill = () => {
    // A stale pid can belong to another program after a reboot, so kill it only while it is still a Python process.
    const pid = existsSync(pidFile) ? readFileSync(pidFile, 'utf8').trim() : '';
    if (/^\d+$/.test(pid) && /pythonw?\.exe/i.test(run('tasklist', ['/FI', `PID eq ${pid}`, '/FO', 'CSV', '/NH']).out)) run('taskkill', ['/PID', pid, '/T', '/F']);
    if (existsSync(pidFile)) rmSync(pidFile, { force: true });
    run('schtasks', ['/End', '/TN', task]);
  };
  return {
    preflight() {},
    present: () => run('schtasks', ['/Query', '/TN', task]).ok,
    install(state) {
      // pythonw has no console, and the supervisor starts its children with CREATE_NO_WINDOW.
      const pythonw = join(dirname(state.python), 'pythonw.exe');
      const runner = existsSync(pythonw) ? pythonw : state.python;
      const body = `<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>couch-proxy: advisor proxy and mitmdump</Description></RegistrationInfo>
  <Triggers><LogonTrigger><Enabled>true</Enabled><UserId>${xml(user)}</UserId></LogonTrigger></Triggers>
  <Principals><Principal id="Author"><UserId>${xml(user)}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal></Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <RestartOnFailure><Interval>PT1M</Interval><Count>999</Count></RestartOnFailure>
    <Enabled>true</Enabled>
  </Settings>
  <Actions Context="Author"><Exec><Command>${xml(runner)}</Command><Arguments>-I "${xml(join(DIR, 'supervise.py'))}"</Arguments></Exec></Actions>
</Task>
`;
      const file = join(DIR, 'task.xml');
      writeFileSync(file, Buffer.concat([Buffer.from([0xff, 0xfe]), Buffer.from(body.replaceAll('\n', '\r\n'), 'utf16le')]));
      must('schtasks', ['/Create', '/TN', task, '/XML', file, '/F'], 'registering the scheduled task');
    },
    async start() {
      kill();
      await sleep(500);
      must('schtasks', ['/Run', '/TN', task], 'starting the scheduled task');
    },
    stop: kill,
    remove() {
      kill();
      run('schtasks', ['/Delete', '/TN', task, '/F']);
    },
    status() {
      const info = run('schtasks', ['/Query', '/TN', task, '/FO', 'LIST']);
      // schtasks labels are localized, so print them as they are.
      console.log(`${task}:\n${info.ok ? info.out.split(/\r?\n/).filter(Boolean).map((line) => `  ${line}`).join('\n') : '  not registered'}`);
    },
  };
};

function services() {
  if (OS === 'darwin') return launchd();
  if (OS === 'linux') return systemd();
  if (OS === 'win32') return taskScheduler();
  return fail(`couch-proxy supports macOS, Linux and Windows, not ${OS}`);
}

// --- checks over the real route

function httpGet(url) {
  return new Promise((done, reject) => {
    http.get(url, { timeout: 3000 }, (res) => {
      let body = '';
      res.on('data', (chunk) => { body += chunk; });
      res.on('end', () => (res.statusCode === 200 ? done(body) : reject(new Error(`HTTP ${res.statusCode}`))));
    }).on('error', reject).on('timeout', function onTimeout() { this.destroy(new Error('timeout')); });
  });
}

async function retry(action, tries, what) {
  let last;
  for (let i = 0; i < tries; i += 1) {
    try { return await action(); } catch (error) { last = error; await sleep(1000); }
  }
  return fail(`${what} (${last?.message})`);
}

function postThroughMitm() {
  return new Promise((done, reject) => {
    const connect = http.request({ host: '127.0.0.1', port: MITM_PORT, method: 'CONNECT', path: 'api.anthropic.com:443', timeout: 20000 });
    connect.on('connect', (res, socket) => {
      if (res.statusCode !== 200) return reject(new Error(`CONNECT answered ${res.statusCode}`));
      const req = https.request({
        host: 'api.anthropic.com', path: '/v1/messages', method: 'POST', timeout: 20000,
        headers: { 'content-type': 'application/json', 'content-length': 2 },
        createConnection: () => tls.connect({ socket, servername: 'api.anthropic.com', ca: readFileSync(CA) }),
      }, (resp) => { resp.resume(); resp.on('end', () => done(resp.statusCode)); });
      req.on('error', reject).on('timeout', () => req.destroy(new Error('timeout')));
      return req.end('{}');
    });
    connect.on('error', reject).on('timeout', () => connect.destroy(new Error('timeout')));
    connect.end();
  });
}

const logLines = () => (existsSync(LOG) ? readFileSync(LOG, 'utf8').split('\n').length : 0);

async function startAndVerify(svc) {
  await svc.start();
  await retry(() => httpGet(HEALTH), 15, `the proxy did not answer on ${HEALTH}. See ${join(DIR, 'proxy.err')}`);
  for (let i = 0; i < 30 && !existsSync(CA); i += 1) await sleep(500);
  if (!existsSync(CA)) fail(`mitmdump did not create its CA at ${CA}. See ${join(DIR, 'mitm.err')}`);
  const before = logLines();
  const code = await retry(postThroughMitm, 10, `no answer through ${MITM_URL}. See ${join(DIR, 'mitm.err')}`);
  for (let i = 0; i < 30 && logLines() <= before; i += 1) await sleep(100);
  if (logLines() <= before) fail(`api.anthropic.com answered ${code} but the request did not pass the proxy. See ${join(DIR, 'mitm.err')}`);
  console.log(`route ok: mitmdump -> proxy -> api.anthropic.com (HTTP ${code} without a key, as expected)`);
}

// --- commands

async function setup(args) {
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
  const python = findPython();
  const mitmdump = findMitmdump();
  if (!svc.present()) {
    for (const port of [PORT, MITM_PORT]) {
      if (!(await portFree(port))) fail(`port ${port} is already in use. Stop that program, or pick other ports with COUCH_PROXY_PORT and COUCH_PROXY_MITM_PORT. Nothing was changed.`);
    }
  }
  checkSettings();

  const state = { python, mitmdump, maxUses: Number(maxUses), port: PORT, mitmPort: MITM_PORT };
  mkdirSync(join(DIR, 'mitm'), { recursive: true });
  mkdirSync(BACKUP, { recursive: true });
  if (OS !== 'win32') { chmodSync(DIR, 0o700); chmodSync(join(DIR, 'mitm'), 0o700); }
  for (const name of ['advisor_proxy.py', 'mitm_addon.py', ...(OS === 'win32' ? ['supervise.py'] : [])]) installFile(name);
  writeMitmConfig();
  writeFileSync(STATE, `${JSON.stringify(state, null, 2)}\n`);
  svc.install(state);
  await startAndVerify(svc);

  routeOn(model);
  console.log(`settings: ${SETTINGS} routes Claude Code through ${MITM_URL} (advisor max_uses=${maxUses} per request)`);
  console.log('done. Restart open Claude Code sessions; new sessions use the proxy.');
}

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
      const result = spawnSync(readState().python, ['-I', join(DIR, 'advisor_proxy.py'), 'stats', ...args], { stdio: 'inherit', env: { ...env, ADVISOR_PROXY_LOG: LOG } });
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
    case 'uninstall':
      routeOff();
      mkdirSync(BACKUP, { recursive: true });
      services().remove();
      console.log('uninstalled: services removed. Restart open Claude Code sessions.');
      return console.log(`logs, backups and the CA key stay in ${DIR}. Delete that folder if you no longer need them.`);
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
