#!/usr/bin/env node
// Caps the advisor server tool through a local proxy that Claude Code reaches via HTTPS_PROXY.
// ANTHROPIC_BASE_URL stays first-party, otherwise Claude Code turns Remote Control off.
import { spawnSync } from 'node:child_process';
import { randomUUID } from 'node:crypto';
import { chmodSync, copyFileSync, existsSync, mkdirSync, readFileSync, renameSync, rmSync, statSync, writeFileSync } from 'node:fs';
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
const SAVED_KEYS = [...ROUTE_KEYS, 'ANTHROPIC_BASE_URL'];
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

const writeState = (state) => writeFileSync(STATE, `${JSON.stringify(state, null, 2)}\n`);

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
  // settings.json can hold API keys, so the replacement keeps the old mode and a new file starts private.
  const mode = existsSync(SETTINGS) ? statSync(SETTINGS).mode & 0o777 : 0o600;
  mkdirSync(dirname(SETTINGS), { recursive: true });
  const tmp = `${SETTINGS}.couch-proxy-tmp`;
  writeFileSync(tmp, `${JSON.stringify(data, null, 2)}\n`, { mode });
  chmodSync(tmp, mode);
  renameSync(tmp, SETTINGS);
}

function routeOn(model) {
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

function routeOff() {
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

// Definitions come from the recorded port, so an install still matches its own definitions after COUCH_PROXY_PORT changes.
const proxyEnv = (state) => ({ ADVISOR_MAX_USES: String(state.maxUses), ADVISOR_PROXY_PORT: String(state.port), ADVISOR_PROXY_LOG: LOG });
const proxyArgs = (state) => [state.python, '-I', join(DIR, 'advisor_proxy.py')];
// The addon path goes on the command line: a non-ASCII home folder could be misread from config.yaml.
const mitmArgs = (state) => [state.mitmdump, '-q', '--set', `confdir=${join(DIR, 'mitm')}`, '-s', join(DIR, 'mitm_addon.py')];
// Ownership needs the executables recorded in couch-proxy.json; without that record no definition counts as ours.
const recorded = () => (existsSync(STATE) ? readState() : null);
// Key order does not matter in a plist, so definitions are compared with sorted keys.
const canonical = (value) => JSON.stringify(value, (key, x) => (x && typeof x === 'object' && !Array.isArray(x) ? Object.fromEntries(Object.entries(x).sort()) : x));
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
  const definitions = (state) => {
    const common = { RunAtLoad: true, KeepAlive: true };
    return [
      { Label: jobs[0], ProgramArguments: proxyArgs(state), EnvironmentVariables: proxyEnv(state), ...common, StandardErrorPath: join(DIR, 'proxy.err') },
      // launchd's default of 256 open files runs out under parallel sessions.
      { Label: jobs[1], ProgramArguments: mitmArgs(state), EnvironmentVariables: { ADVISOR_PROXY_PORT: String(state.port) }, SoftResourceLimits: { NumberOfFiles: 8192 }, ...common, StandardErrorPath: join(DIR, 'mitm.err'), StandardOutPath: join(DIR, 'mitm.err') },
    ];
  };
  return {
    preflight() {},
    present: () => jobs.some(loaded),
    owners(state) {
      return jobs.map((label, i) => {
        // A loaded job is judged by the plist launchd actually loaded, which must be the one setup wrote.
        const info = run('launchctl', ['print', `${domain}/${label}`]);
        if (info.ok && info.out.match(/^\s*path = (.+)$/m)?.[1]?.trim() !== file(label)) return 'foreign';
        const path = file(label);
        if (!existsSync(path)) return info.ok ? 'foreign' : 'none';
        if (!state) return 'foreign';
        // The whole plist must be what setup writes, so keys such as Program cannot swap the command.
        let found;
        try { found = JSON.parse(run('plutil', ['-convert', 'json', '-o', '-', path]).out); } catch { return 'foreign'; }
        return canonical(found) === canonical(definitions(state)[i]) ? 'ours' : 'foreign';
      });
    },
    definitionFiles: () => jobs.map(file),
    reload() {},
    runtime: () => jobs.map(loaded),
    async restoreRuntime(wasLoaded) {
      for (const [i, label] of jobs.entries()) {
        run('launchctl', ['bootout', `${domain}/${label}`]);
        for (let n = 0; n < 50 && loaded(label); n += 1) await sleep(200);
        if (wasLoaded[i]) must('launchctl', ['bootstrap', domain, file(label)], `starting ${label}`);
      }
    },
    install(state) {
      mkdirSync(agents, { recursive: true });
      definitions(state).forEach((dict, i) => writeFileSync(file(jobs[i]), plist(dict)));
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
  // systemd expands % specifiers in ExecStart and Environment, but $ variables only in ExecStart.
  const quote = (v) => `"${String(v).replaceAll('\\', '\\\\').replaceAll('"', '\\"').replaceAll('%', '%%')}"`;
  const arg = (v) => quote(v).replaceAll('$', '$$$$');
  const unit = (description, args, vars, log) => [
    '[Unit]', `Description=${description}`, '',
    '[Service]', `ExecStart=${args.map(arg).join(' ')}`,
    ...Object.entries(vars).map(([k, v]) => `Environment=${quote(`${k}=${v}`)}`),
    'Restart=always', 'RestartSec=2', 'LimitNOFILE=8192',
    `StandardOutput=append:${log.replaceAll('%', '%%')}`, `StandardError=append:${log.replaceAll('%', '%%')}`, '',
    '[Install]', 'WantedBy=default.target', '',
  ].join('\n');
  const texts = (state) => [
    unit('couch-proxy advisor proxy', proxyArgs(state), proxyEnv(state), join(DIR, 'proxy.err')),
    unit('couch-proxy mitmdump', mitmArgs(state), { ADVISOR_PROXY_PORT: String(state.port) }, join(DIR, 'mitm.err')),
  ];
  return {
    preflight() {
      if (!which('systemctl') || !ctl('show-environment').ok) fail('couch-proxy runs its services with systemd user units, and `systemctl --user` is not available here (common in WSL without systemd and in containers). Nothing was changed.');
    },
    present: () => jobs.some((job) => ctl('is-active', '--quiet', job).ok),
    owners(state) {
      return jobs.map((job, i) => {
        const path = existsSync(join(units, job)) ? join(units, job) : ctl('show', '-p', 'FragmentPath', '--value', job).out;
        if (!path || !existsSync(path)) return ctl('is-active', '--quiet', job).ok ? 'foreign' : 'none';
        // The unit must be exactly what setup writes, with no drop-in that could add or override a command.
        if (!state || ctl('show', '-p', 'DropInPaths', '--value', job).out) return 'foreign';
        return readFileSync(path, 'utf8') === texts(state)[i] ? 'ours' : 'foreign';
      });
    },
    definitionFiles: () => jobs.map((job) => join(units, job)),
    reload() { must('systemctl', ['--user', 'daemon-reload'], 'systemd reload'); },
    runtime: () => jobs.map((job) => ({ active: ctl('is-active', '--quiet', job).ok, enabled: ctl('is-enabled', '--quiet', job).ok })),
    async restoreRuntime(was) {
      for (const [i, job] of jobs.entries()) {
        must('systemctl', ['--user', was[i].enabled ? 'enable' : 'disable', job], `restoring whether ${job} starts at login`);
        must('systemctl', ['--user', was[i].active ? 'restart' : 'stop', job], `restoring whether ${job} runs`);
      }
    },
    install(state) {
      mkdirSync(units, { recursive: true });
      texts(state).forEach((text, i) => writeFileSync(join(units, jobs[i]), text));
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
  // setup records the executable it registers; only a state from before that record is recomputed.
  const pickRunner = (python) => {
    // pythonw has no console, and the supervisor starts its children with CREATE_NO_WINDOW.
    const pythonw = join(dirname(python), 'pythonw.exe');
    return existsSync(pythonw) ? pythonw : python;
  };
  const runner = (state) => state.runner ?? pickRunner(state.python);
  // A stale pid can belong to another program after a reboot, so it counts only while its command line runs this supervise.py.
  const supervisor = () => {
    const pid = existsSync(pidFile) ? readFileSync(pidFile, 'utf8').trim() : '';
    const commandLine = /^\d+$/.test(pid) ? run('powershell', ['-NoProfile', '-NonInteractive', '-Command', `(Get-CimInstance Win32_Process -Filter 'ProcessId=${pid}').CommandLine`]).out : '';
    return commandLine.toLowerCase().includes(join(DIR, 'supervise.py').toLowerCase()) ? pid : null;
  };
  const kill = () => {
    const pid = supervisor();
    if (pid) run('taskkill', ['/PID', pid, '/T', '/F']);
    if (existsSync(pidFile)) rmSync(pidFile, { force: true });
    run('schtasks', ['/End', '/TN', task]);
  };
  return {
    preflight() {},
    present: () => run('schtasks', ['/Query', '/TN', task]).ok,
    owners(state) {
      const query = run('schtasks', ['/Query', '/TN', task, '/XML']);
      if (!query.ok) return ['none'];
      if (!state) return ['foreign'];
      // The Actions collection must hold this one Exec and nothing else.
      const blocks = [...query.out.matchAll(/<Actions\b[^>]*>([\s\S]*?)<\/Actions>/g)];
      if (blocks.length !== 1) return ['foreign'];
      const actions = blocks[0][1].replace(/\s+</g, '<').replace(/>\s+/g, '>').trim().toLowerCase();
      return [actions === `<exec><command>${xml(runner(state))}</command><arguments>-I "${xml(join(DIR, 'supervise.py'))}"</arguments></exec>`.toLowerCase() ? 'ours' : 'foreign'];
    },
    definitionFiles: () => [join(DIR, 'task.xml')],
    runtime() {
      const query = run('schtasks', ['/Query', '/TN', task, '/XML']);
      const settings = query.out.match(/<Settings>[\s\S]*?<\/Settings>/)?.[0] ?? '';
      return { exists: query.ok, enabled: !/<Enabled>\s*false\s*<\/Enabled>/i.test(settings), running: Boolean(supervisor()) };
    },
    async restoreRuntime(was) {
      kill();
      if (!was.exists) {
        must('schtasks', ['/Delete', '/TN', task, '/F'], 'removing the scheduled task setup registered');
        if (run('schtasks', ['/Query', '/TN', task]).ok) fail(`the scheduled task ${task} is still registered after deleting it`);
        return;
      }
      must('schtasks', ['/Change', '/TN', task, was.enabled ? '/ENABLE' : '/DISABLE'], 'restoring whether the scheduled task is enabled');
      if (!was.running) return;
      await sleep(500);
      must('schtasks', ['/Run', '/TN', task], 'starting the scheduled task');
    },
    reload() {
      if (existsSync(join(DIR, 'task.xml'))) must('schtasks', ['/Create', '/TN', task, '/XML', join(DIR, 'task.xml'), '/F'], 'registering the scheduled task');
    },
    install(state) {
      state.runner = pickRunner(state.python);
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
  <Actions Context="Author"><Exec><Command>${xml(runner(state))}</Command><Arguments>-I "${xml(join(DIR, 'supervise.py'))}"</Arguments></Exec></Actions>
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

function checkOwnership(svc, what) {
  if (svc.owners(recorded()).includes('foreign')) fail(`a service named ${NAME} exists but does not run exactly the commands recorded in ${join(DIR, 'couch-proxy.json')}, so couch-proxy cannot tell that it created it. Pick another name with COUCH_PROXY_LABEL, or remove that service yourself. ${what}`);
}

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


async function startAndVerify(svc) {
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
  const managedFiles = [SETTINGS, STATE, join(DIR, 'mitm', 'config.yaml'), ...['advisor_proxy.py', 'mitm_addon.py', 'supervise.py'].map((name) => join(DIR, name)), ...svc.definitionFiles()];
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
    for (const name of ['advisor_proxy.py', 'mitm_addon.py', ...(OS === 'win32' ? ['supervise.py'] : [])]) installFile(name);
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
