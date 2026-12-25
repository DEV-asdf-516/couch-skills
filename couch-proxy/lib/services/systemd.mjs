import { existsSync, mkdirSync, readFileSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { BACKUP, DIR, HOME, NAME, env } from '../config.mjs';
import { fail, must, run, which } from '../runtime.mjs';
import { mitmArgs, proxyArgs, proxyEnv } from './commands.mjs';

export const systemd = () => {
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
