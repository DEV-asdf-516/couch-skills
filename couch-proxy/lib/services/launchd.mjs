import { existsSync, mkdirSync, renameSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { BACKUP, DIR, HOME, NAME } from '../config.mjs';
import { must, run, sleep } from '../runtime.mjs';
import { mitmArgs, proxyArgs, proxyEnv, xml } from './commands.mjs';

// Key order does not matter in a plist, so definitions are compared with sorted keys.
const canonical = (value) => JSON.stringify(value, (key, x) => (x && typeof x === 'object' && !Array.isArray(x) ? Object.fromEntries(Object.entries(x).sort()) : x));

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

export const launchd = () => {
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
