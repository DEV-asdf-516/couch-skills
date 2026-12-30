import { existsSync, mkdirSync, readFileSync, realpathSync, renameSync, writeFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { basename, dirname, join, resolve, sep } from 'node:path';
import { parseDocument } from './document.mjs';
import { importDocument } from './import.mjs';
import { openReport, protectedFacts } from './report.mjs';
import { diagnostic, makeResult } from './rules.mjs';

export function couchHome() {
  return process.env.COUCH_REPORT_HOME || join(homedir(), '.claude', 'couch-report');
}

export function workspacePaths(reportPath) {
  const report = resolve(reportPath);
  const dir = dirname(report);
  const state = join(dir, '.couch-report');
  return {
    dir,
    report,
    state,
    baseline: join(state, 'baseline.json'),
    record: join(state, 'record.json'),
    build: join(state, 'build'),
    log: join(state, 'log.jsonl'),
    out: join(dir, 'out'),
  };
}

export function writeFileAtomic(path, data) {
  mkdirSync(dirname(path), { recursive: true });
  const temp = join(dirname(path), `.${basename(path)}.${process.pid}.tmp`);
  writeFileSync(temp, data);
  renameSync(temp, path);
}

export function writeJsonAtomic(path, value) {
  writeFileAtomic(path, `${JSON.stringify(value, null, 2)}\n`);
}

export function readRegistry() {
  const path = join(couchHome(), 'registry.json');
  return existsSync(path) ? JSON.parse(readFileSync(path, 'utf8')) : { workspaces: {}, slugs: {}, stops: {} };
}

export function updateRegistry(mutator) {
  const registry = readRegistry();
  mutator(registry);
  writeJsonAtomic(join(couchHome(), 'registry.json'), registry);
  return registry;
}

export function workspaceOf(registry, path) {
  return Object.keys(registry.workspaces)
    .filter((dir) => path === dir || path.startsWith(`${dir}${sep}`))
    .sort((a, b) => b.length - a.length)[0];
}

export function initWorkspace(dir, { name, from } = {}) {
  const paths = workspacePaths(join(resolve(dir), 'report.json'));
  if (existsSync(paths.report)) throw new Error(`report.json already exists: ${paths.report}`);
  mkdirSync(paths.state, { recursive: true });
  mkdirSync(paths.out, { recursive: true });
  const skeleton = {
    document: {
      name: name ?? basename(paths.dir),
      meta: [],
      lang: 'ko',
      profile: 'default',
      output: { formats: ['html'], target: 'file', theme: 'light' },
    },
    sources: [],
    entities: [],
    metrics: [],
    calculations: [],
    findings: [],
    actions: [],
    sections: [],
    summaryRefs: [],
    recommendationRefs: [],
    tables: [],
    charts: [],
    quotes: [],
    directives: [],
  };
  const imported = from === undefined ? { report: skeleton, diagnostics: [] } : importDocument(parseDocument(from, readFileSync(from, 'utf8')), from);
  writeJsonAtomic(paths.report, imported.report);
  const key = realpathSync(paths.dir);
  updateRegistry((registry) => {
    registry.workspaces[key] ??= { sessions: [], stale: false };
  });
  return { reportPath: paths.report, diagnostics: imported.diagnostics };
}

export function freeze(reportPath, { reselect = false } = {}) {
  const paths = workspacePaths(reportPath);
  if (existsSync(paths.baseline) && !reselect) {
    return makeResult('freeze', [
      diagnostic('INPUT', reportPath, { message: 'baseline already exists; content reselection needs freeze --reselect' }),
    ]);
  }
  const { report, diagnostics } = openReport(reportPath);
  if (diagnostics.length) return makeResult('freeze', diagnostics);
  writeJsonAtomic(paths.baseline, { ...protectedFacts(report), reselected: reselect });
  return makeResult('freeze', [], { directives: report.directives.length });
}

export function readBaseline(reportPath) {
  const { baseline } = workspacePaths(reportPath);
  const missing = (why) =>
    diagnostic('INPUT', reportPath, { message: `baseline ${why}: run freeze ${reportPath} before this command` });
  if (!existsSync(baseline)) return missing('missing');
  let value;
  try {
    value = JSON.parse(readFileSync(baseline, 'utf8'));
  } catch {
    return missing('unreadable');
  }
  const isMap = (v) => v !== null && typeof v === 'object' && !Array.isArray(v);
  const valid =
    isMap(value) &&
    isMap(value.metrics) &&
    isMap(value.entities) &&
    isMap(value.findings) &&
    typeof value.reselected === 'boolean' &&
    Object.keys(value).length === 4;
  return valid ? value : missing('invalid');
}
