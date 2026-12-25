import { existsSync, readFileSync, rmSync, writeFileSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { DIR, NAME, env } from '../config.mjs';
import { fail, must, run, sleep } from '../runtime.mjs';
import { xml } from './commands.mjs';

export const taskScheduler = () => {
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
