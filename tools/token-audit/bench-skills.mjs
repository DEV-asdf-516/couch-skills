import { execFileSync } from 'node:child_process';
import { cpSync, existsSync, mkdirSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { digest, exec, scratch, tally } from './bench-runtime.mjs';

const REPORT_SIZES = [30, 150];

function violatingReport(fixture, count) {
  const report = structuredClone(fixture);
  report.actions[1].do = '{e:ent-step}  단계 구간별 소요 시간 측정';
  for (let i = 0; i < count; i++) {
    report.findings.push({ id: `f-bench-${i}`, kind: 'status', claim: `{e:ent-batch} 상태 ${String.fromCharCode(0xac00 + i)}`, conditions: [], certainty: 'observed', evidenceRefs: [], actionRefs: ['a-cache'] });
  }
  return report;
}

export function reportRows(t, tree, label, fixture) {
  const skill = 'couch-report';
  const scenarios = [...REPORT_SIZES.map((size) => `fix-loop-${size}`), 'render-text'];
  if (!existsSync(join(tree, 'couch-report/node_modules'))) {
    return scenarios.map((scenario) => ({ skill, scenario, tree: label, skipped: 'couch-report/node_modules is missing in this tree' }));
  }
  const cli = join(tree, 'couch-report/scripts/cli.mjs');
  const env = { PATH: process.env.PATH, HOME: scratch(t, 'bench-home-'), COUCH_REPORT_HOME: scratch(t, 'bench-report-home-') };
  const skillText = readFileSync(join(tree, 'couch-report/SKILL.md'), 'utf8');
  const procedure = /^4\. `S fix /m.test(skillText) ? ['fix'] : ['lint', 'fix', 'lint'];
  const rows = REPORT_SIZES.map((size) => {
    const path = join(scratch(t, 'bench-ws-'), 'report.json');
    writeFileSync(path, JSON.stringify(violatingReport(fixture, size), null, 2));
    const frozen = exec(process.execPath, [cli, 'freeze', path], { env });
    if (frozen.status !== 0) return { skill, scenario: `fix-loop-${size}`, tree: label, failed: 'freeze failed' };
    const runs = procedure.map((command) => exec(process.execPath, [cli, command, path], { env }));
    const lint = exec(process.execPath, [cli, 'lint', path, '--json'], { env }).stdout.replaceAll(path, '<report>');
    return { skill, scenario: `fix-loop-${size}`, tree: label, ...tally(runs), result: digest(readFileSync(path, 'utf8') + lint) };
  });
  const items = ['RENDER-001', 'RENDER-002', 'RENDER-003'].flatMap((ruleId) =>
    [320, 390, 1440].flatMap((viewport) => ['light', 'dark'].map((theme) => ({ ruleId, viewport, theme, message: `${ruleId.toLowerCase()} synthetic failure` }))),
  );
  items.push({ ruleId: 'INPUT', message: 'render check incomplete: synthetic timeout' });
  const script = `
    const { diagnostic, formatResult, makeResult } = await import(${JSON.stringify(pathToFileURL(join(tree, 'couch-report/scripts/lib/rules.mjs')).href)});
    const items = ${JSON.stringify(items)};
    const found = items.map((item) => diagnostic(item.ruleId, '/bench/out/report.html', { message: item.ruleId === 'INPUT' ? item.message : item.viewport + 'px ' + item.theme + ': ' + item.message, field: 'render' }));
    process.stdout.write(formatResult(makeResult('export', found, { states: { renderCheck: 'FAIL' } })) + '\\n');`;
  const render = exec(process.execPath, ['--input-type=module', '-e', script], { env });
  const covered = items.every((item) => render.stdout.includes(item.ruleId) && (!item.viewport || (render.stdout.includes(String(item.viewport)) && render.stdout.includes(item.theme))));
  rows.push({ skill, scenario: 'render-text', tree: label, ...tally([render]), result: covered ? 'every rule, viewport and theme named' : 'a rule, viewport or theme is missing' });
  return rows;
}

export function proseText(hits) {
  const subjects = Array.from({ length: 40 }, (_, i) => `${i + 1}번 배치`);
  return subjects.map((subject, i) => (i < hits ? `요약하면 ${subject} 작업이 끝났습니다.` : `${subject} 작업은 금요일에 끝났습니다.`)).join('\n') + '\n';
}

export function proseRows(t, tree, label, files) {
  const check = join(tree, 'couch-prose/check.mjs');
  const env = { PATH: process.env.PATH };
  const rules = exec(process.execPath, [check, '--rules'], { env });
  const rows = [{ skill: 'couch-prose', scenario: 'rules', tree: label, ...tally([rules]), stdout: rules.stdout }];
  rows[0].result = digest(rows[0].stdout ?? '');
  for (const [hits, file] of files) {
    const run = exec(process.execPath, [check, file], { env });
    const found = [...run.stdout.matchAll(/^(PROSE-\d+) \S+:(\d+) ("[^"\n]*")/gm)].map((match) => match.slice(1).join(' ')).sort();
    rows.push({ skill: 'couch-prose', scenario: `check-${hits}`, tree: label, ...tally([run]), result: `${found.length} hits ${digest(found.join('\n'))}` });
  }
  return rows;
}

function reviewWorkspace(t, tree, count) {
  const work = scratch(t, 'bench-review-');
  for (const name of ['couch-review', 'couch-comments']) cpSync(join(tree, name), join(work, name), { recursive: true });
  const repo = join(work, 'repo');
  const env = { PATH: process.env.PATH, HOME: join(work, 'home'), GIT_CONFIG_NOSYSTEM: '1', GIT_CONFIG_GLOBAL: '/dev/null' };
  mkdirSync(env.HOME);
  execFileSync('git', ['init', '-q', repo], { env });
  execFileSync('git', ['-c', 'user.name=bench', '-c', 'user.email=bench@example.invalid', '-c', 'commit.gpgsign=false', 'commit', '-q', '--allow-empty', '-m', 'init'], { cwd: repo, env });
  const names = Array.from({ length: count }, (_, i) => `src/file-${String(i).padStart(3, '0')}.txt`);
  mkdirSync(join(repo, 'src'));
  for (const name of names) writeFileSync(join(repo, name), 'first\n');
  const sync = (command, input, ...args) => exec(process.execPath, [join(work, 'couch-review/scripts/sync.mjs'), repo, command, ...args], { env, input });
  return { repo, names, sync };
}

export function reviewRows(t, tree, label) {
  const large = reviewWorkspace(t, tree, 112);
  large.sync('build');
  writeFileSync(join(large.repo, '.git/couch-review/artifact.json'), JSON.stringify({ slug: 'bench' }));
  large.sync('published', '', 'v1');
  for (const name of large.names) writeFileSync(join(large.repo, name), 'second\n');
  const planned = large.sync('plan');
  const queries = planned.stdout.split('\n').filter((line) => /db_query/.test(line)).join('\n');
  const rows = [{ skill: 'couch-review', scenario: 'plan-112', tree: label, ...tally([planned]), result: `db_query ${digest(queries)}` }];
  const first = reviewWorkspace(t, tree, 3);
  const plan = first.sync('plan');
  const runs = [plan];
  if (/then remap/.test(plan.stdout)) runs.push(first.sync('remap', ''));
  const built = first.sync('build');
  runs.push(built);
  rows.push({ skill: 'couch-review', scenario: 'first-publish', tree: label, ...tally(runs), result: `build exit ${built.status} ${digest(built.stdout.replaceAll(first.repo, '<repo>').replace(/\d+(\.\d+)?\s?ms/g, '<ms>'))}` });
  return rows;
}

export function handoverRows(t, bins) {
  const home = scratch(t, 'bench-handover-');
  for (let i = 0; i < 200; i++) {
    const id = `s-${String(i).padStart(3, '0')}`;
    const time = new Date(Date.UTC(2026, 4, 1, 0, i)).toISOString();
    const row = { type: 'user', uuid: `${id}-u0`, parentUuid: null, sessionId: id, timestamp: time, version: '2.1.300', cwd: '/work/demo', isSidechain: false, message: { role: 'user', content: 'hello' }, origin: { kind: 'human' } };
    mkdirSync(join(home, 'claude/projects/-work-demo'), { recursive: true });
    writeFileSync(join(home, `claude/projects/-work-demo/${id}.jsonl`), `${JSON.stringify(row)}\n`);
  }
  mkdirSync(join(home, 'home'));
  mkdirSync(join(home, 'work'));
  const env = { HOME: join(home, 'home'), CLAUDE_CONFIG_DIR: join(home, 'claude'), CODEX_HOME: join(home, 'codex') };
  return Object.entries(bins).map(([label, bin]) => {
    const row = { skill: 'couch-handover', scenario: 'list-200', tree: label };
    const run = exec(bin, ['list'], { cwd: join(home, 'work'), env });
    if (!run.started) return { ...row, skipped: 'the couch-handover binary could not be started' };
    const json = exec(bin, ['list', '--format', 'json'], { cwd: join(home, 'work'), env }).stdout;
    const shown = run.stdout.split('\n').map((line) => line.split('\t')[2]).filter((id) => /^s-\d{3}$/.test(id ?? ''));
    return { ...row, ...tally([run]), result: `json ${digest(json)}`, shown };
  });
}
