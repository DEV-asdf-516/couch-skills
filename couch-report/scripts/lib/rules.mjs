import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { proseRules } from '../../../couch-prose/load.mjs';
import { protectedFacts, referenceGraph, validateReport } from './report.mjs';

const readPackageJson = (relative) => JSON.parse(readFileSync(new URL(`../../${relative}`, import.meta.url), 'utf8'));
const MAX_LINES = 80;
export const SHARED_PROSE = fileURLToPath(new URL('../../../couch-prose/', import.meta.url));

const EXAMPLE_BASE = {
  document: {
    name: '처리 성능 점검',
    meta: [{ label: '기간', value: '2026-10 ~ 2026-11' }],
    lang: 'ko',
    profile: 'default',
    output: { formats: ['html'], target: 'file', theme: 'light' },
  },
  sources: [{ id: 's1', title: '처리 기록', file: 'data/run-log.csv', locator: 'rows 2-41' }],
  entities: [{ id: 'e1', text: '정산 배치', kind: 'name' }],
  metrics: [
    { id: 'm1', raw: '240ms', value: '240', unit: 'ms', period: '2026-10', subject: 'e1', sourceRef: 's1', certainty: 'observed', key: true },
    { id: 'm2', raw: '180ms', value: '180', unit: 'ms', period: '2026-11', subject: 'e1', sourceRef: 's1', certainty: 'observed', key: true },
  ],
  calculations: [
    { id: 'c1', op: 'pctChange', inputs: ['m1', 'm2'], axis: 'period', unit: '%', round: { places: 0, mode: 'half-up' }, display: 'abs' },
  ],
  findings: [
    {
      id: 'f1',
      kind: 'status',
      claim: '{e:e1} 평균 처리 시간 {m:m1}에서 {m:m2}로 {c:c1} 감소',
      conditions: [],
      certainty: 'observed',
      evidenceRefs: ['m1', 'm2', 'c1'],
      actionRefs: ['a1'],
    },
  ],
  actions: [
    {
      id: 'a1',
      title: '조회 결과 캐시 적용',
      kind: 'direct',
      do: '{e:e1} 조회 결과 캐시 적용',
      effect: { kind: 'time', sentence: '처리 시간 추가 단축' },
      conditions: [],
      status: '미적용',
      findingRefs: ['f1'],
      entityRefs: ['e1'],
    },
  ],
  sections: [
    {
      id: 'perf',
      title: '처리 성능',
      subsections: [{ id: 'perf-time', title: '처리 시간', findingRefs: ['f1'], actionRef: 'a1', tableRefs: ['t1'], chartRefs: [] }],
    },
  ],
  summaryRefs: [{ ref: 'f1' }],
  recommendationRefs: ['a1'],
  tables: [
    {
      id: 't1',
      title: '기간별 처리 시간',
      columns: [
        { id: 'period', label: '기간', kind: 'label' },
        { id: 'time', label: '평균 처리 시간', kind: 'metric' },
      ],
      rows: [
        { id: 'r1', cells: ['이전 기간', '{m:m1}'] },
        { id: 'r2', cells: ['최근 기간', '{m:m2}'] },
      ],
      findingRefs: ['f1'],
    },
  ],
  charts: [],
  diagrams: [],
  quotes: [],
  directives: [],
};

export function diagnostic(ruleId, file, { line = 0, column = 0, astPath = '', message, field = null, severity = 'error' }) {
  return { ruleId, severity, file, line, column, astPath, message, field };
}

const SENTENCE_SLOTS = {
  claim: '/findings/0/claim',
  condition: '/findings/0/conditions/-',
  action: '/actions/0/do',
  effect: '/actions/0/effect/sentence',
  status: '/actions/0/status',
  summary: '/summaryRefs/0/summary',
  heading: '/sections/0/subsections/0/title',
};

function withSharedProse(rules) {
  const shared = new Map(proseRules().map((rule) => [rule.id, rule]));
  const merged = rules.map((rule) => {
    const source = shared.get(rule.id);
    if (!source) return rule;
    const unused = new Map(source.patterns.map((pattern) => [pattern.id, pattern.re]));
    const patterns = rule.patterns.map(({ use, ...binding }) => {
      const re = unused.get(use);
      if (!re) throw new Error(`${rule.id}: unknown or repeated shared pattern "${use}"`);
      unused.delete(use);
      return { re, ...binding };
    });
    if (unused.size) throw new Error(`${rule.id}: shared patterns not used: ${[...unused.keys()].join(', ')}`);
    return { ...rule, purpose: source.purpose, patterns };
  });
  const missing = [...shared.keys()].filter((id) => !rules.some((rule) => rule.id === id));
  if (missing.length) throw new Error(`shared rules not registered: ${missing.join(', ')}`);
  return merged;
}

let loaded;

export function loadRules() {
  loaded ??= load();
  return loaded;
}

async function load() {
  const registry = readPackageJson('rules/rules.json');
  const rules = withSharedProse(registry.rules);
  const profile = readPackageJson('rules/profiles/default.json');
  const principles = new Set(registry.principles.map((p) => p.id));
  const modules = new Map();
  const checkers = new Map();
  for (const rule of rules) {
    if (!principles.has(rule.principle)) throw new Error(`${rule.id}: unknown principle "${rule.principle}"`);
    const match = /^([a-z][a-z-]*)\.([A-Za-z_][A-Za-z0-9_]*)$/.exec(rule.checker);
    if (!match) throw new Error(`${rule.id}: invalid checker name "${rule.checker}"`);
    if (!modules.has(match[1])) {
      try {
        modules.set(match[1], await import(new URL(`./${match[1]}.mjs`, import.meta.url)));
      } catch (error) {
        throw new Error(`${rule.id}: checker module "${match[1]}" failed to load: ${error.message}`);
      }
    }
    const checker = modules.get(match[1])[match[2]];
    if (typeof checker !== 'function') throw new Error(`${rule.id}: checker "${rule.checker}" is not exported`);
    checkers.set(rule.id, checker);
  }
  for (const id of profile.required) {
    if (!checkers.has(id)) throw new Error(`profile ${profile.id}: unknown required rule ${id}`);
  }
  return { version: registry.version, principles: registry.principles, rules, profile, checkers };
}

function toDiagnostic(rule, context, found) {
  const at = found.line === undefined ? context.locate(found.pointer) : { line: found.line, column: found.column };
  return diagnostic(rule.id, context.file, {
    ...at,
    astPath: found.astPath ?? found.pointer,
    message: found.message,
    field: found.field ?? null,
    severity: rule.severity,
  });
}

export async function runChecks(context, stage) {
  const { rules, profile, checkers } = await loadRules();
  const fault = process.env.COUCH_REPORT_FAULT ?? '';
  const skipped = fault.startsWith('skip-rule:') ? fault.slice('skip-rule:'.length) : null;
  const diagnostics = [];
  const executed = [];
  for (const rule of rules) {
    if (rule.stage !== stage || !rule.appliesTo.includes(context.kind) || !profile.required.includes(rule.id)) continue;
    if (rule.id === skipped) {
      diagnostics.push(diagnostic('INPUT', context.file, { message: `required rule ${rule.id} was not executed` }));
      continue;
    }
    for (const found of checkers.get(rule.id)(context, rule)) diagnostics.push(toDiagnostic(rule, context, found));
    executed.push(rule.id);
  }
  if (context.kind !== 'report') return { diagnostics, executed };
  return { diagnostics: applyDirectives(context, diagnostics, rules, profile), executed };
}

function applyDirectives(context, diagnostics, rules, profile) {
  const ruleIds = new Set(rules.map((r) => r.id));
  const invalid = [];
  const preserved = [];
  context.report.directives.forEach((d, i) => {
    const at = { ...context.locate(`/directives/${i}`), astPath: `/directives/${i}` };
    for (const id of d.rules.filter((r) => !ruleIds.has(r))) {
      invalid.push(diagnostic('INPUT', context.file, { ...at, message: `directive ${d.id} names unknown rule ${id}`, field: 'rules' }));
    }
    const namesAll = [...ruleIds].every((id) => d.rules.includes(id));
    if (namesAll) invalid.push(diagnostic('INPUT', context.file, { ...at, message: `directive ${d.id} names every rule; list only the rules to skip`, field: 'rules' }));
    if (d.kind === 'profile' && !Object.hasOwn(profile.parameters, d.parameter)) {
      invalid.push(diagnostic('INPUT', context.file, { ...at, message: `directive ${d.id} sets undeclared profile parameter ${d.parameter}`, field: 'parameter' }));
    }
    if (d.kind !== 'preserve' || namesAll) return;
    for (const ref of d.refs) {
      const target = context.graph.ids.get(ref);
      if (target) preserved.push({ rules: d.rules, pointer: target.pointer });
    }
  });
  const kept = diagnostics.filter(
    (diag) => !preserved.some((p) => p.rules.includes(diag.ruleId) && (diag.astPath === p.pointer || diag.astPath.startsWith(`${p.pointer}/`))),
  );
  return [...kept, ...invalid];
}

function applySet(target, set) {
  for (const [pointer, value] of Object.entries(set)) {
    const keys = pointer.split('/').slice(1);
    const last = keys.pop();
    const parent = keys.reduce((node, key) => node[key], target);
    if (value === null) {
      if (Array.isArray(parent)) parent.splice(Number(last), 1);
      else delete parent[last];
    } else if (Array.isArray(parent) && last === '-') parent.push(value);
    else parent[last] = value;
  }
  return target;
}

export async function runExample(ruleId, example) {
  const { rules, checkers } = await loadRules();
  const rule = rules.find((r) => r.id === ruleId);
  const file = `example.${example.kind}`;
  let context;
  if (example.kind === 'report') {
    const report = applySet(structuredClone(EXAMPLE_BASE), example.value.set);
    const before = example.value.before ? applySet(structuredClone(EXAMPLE_BASE), example.value.before) : report;
    const locate = () => ({ line: 0, column: 0 });
    const invalid = validateReport(report, locate, file);
    if (invalid.length) return invalid;
    context = { kind: 'report', file, report, locate, baseline: protectedFacts(before), graph: referenceGraph(report) };
  } else if (example.kind === 'sentence') {
    return runExample(ruleId, { kind: 'report', value: { set: { [SENTENCE_SLOTS[example.role]]: example.value } } });
  } else if (['markdown', 'html', 'css'].includes(example.kind)) {
    const { parseDocument } = await import('./document.mjs');
    context = { kind: example.kind, file, doc: parseDocument(file, example.value) };
  } else {
    throw new Error(`${ruleId}: unsupported example kind "${example.kind}"`);
  }
  return sortDiagnostics(checkers.get(rule.id)(context, rule).map((found) => toDiagnostic(rule, context, found)));
}

function sortDiagnostics(diagnostics) {
  const cmp = (a, b) => (a < b ? -1 : a > b ? 1 : 0);
  return diagnostics.sort(
    (a, b) =>
      cmp(a.file, b.file) || a.line - b.line || a.column - b.column || cmp(a.ruleId, b.ruleId) || cmp(a.astPath, b.astPath) || cmp(a.message, b.message),
  );
}

export function makeResult(command, diagnostics, { states = {}, directives = 0 } = {}) {
  const sorted = sortDiagnostics([...diagnostics]);
  const errored = sorted.some((d) => d.ruleId === 'INPUT') || Object.values(states).includes('INCOMPLETE');
  const status = errored ? 'error' : sorted.some((d) => d.severity === 'error') ? 'fail' : 'ok';
  return { command, status, diagnostics: sorted, states, directives };
}

const RENDER_PREFIX = /^(\d+px \S+): ([\s\S]*)$/;
const MAX_POINTERS = 10;

function mergeRenderFailures(diagnostics) {
  const merged = [];
  const byFailure = new Map();
  for (const d of diagnostics) {
    const match = d.field === 'render' && d.ruleId !== 'INPUT' ? RENDER_PREFIX.exec(d.message) : null;
    if (!match) {
      merged.push(d);
      continue;
    }
    const key = JSON.stringify([d.file, d.ruleId, match[2]]);
    const first = byFailure.get(key);
    if (first) {
      first.pairs.push(match[1]);
      continue;
    }
    const entry = { ...d, pairs: [match[1]], failure: match[2] };
    byFailure.set(key, entry);
    merged.push(entry);
  }
  return merged.map((d) => (d.pairs ? { ...d, message: `${d.pairs.join(', ')}: ${d.failure}` } : d));
}

function fixLine({ applied, reverted }) {
  const shown = applied.slice(0, MAX_POINTERS).join(', ');
  const more = applied.length > MAX_POINTERS ? ` (+${applied.length - MAX_POINTERS} more)` : '';
  return `fix: applied ${applied.length} edit(s)${shown ? `: ${shown}${more}` : ''} reverted ${reverted.length}`;
}

export function formatResult(result, { json = false } = {}) {
  const { command, status, diagnostics, states, directives } = result;
  if (json) return JSON.stringify({ command, status, diagnostics, states });
  const printed = mergeRenderFailures(diagnostics);
  const lines = [];
  let file;
  for (const d of printed.slice(0, MAX_LINES)) {
    if (d.file !== file) lines.push(`file ${d.file}`);
    file = d.file;
    lines.push(`${d.ruleId} ${d.line}:${d.column} ${d.message}${d.field ? ` [${d.field}]` : ''}`);
  }
  if (printed.length > MAX_LINES) lines.push(`... ${printed.length - MAX_LINES} more`);
  if (result.applied) lines.push(fixLine(result));
  lines.push(
    status === 'ok'
      ? `${command}: ok directives=${directives}`
      : `${command}: FAIL errors=${diagnostics.length} directives=${directives}`,
  );
  return lines.join('\n');
}

export function ruleBlock(rule, principles) {
  const principle = principles.find((p) => p.id === rule.principle);
  const example = (list) => (list.length ? `\`${JSON.stringify(list[0].value)}\` (${list[0].kind})` : 'none');
  return [
    `## ${rule.id}`,
    '',
    `- principle: ${principle.name} (${principle.id})`,
    `- purpose: ${rule.purpose}`,
    `- applies to: ${rule.appliesTo.join(', ')}`,
    `- stage: ${rule.stage}, severity: ${rule.severity}, fixable: ${rule.fixable ? 'yes' : 'no'}`,
    `- scope: ${rule.scope}`,
    `- exclusions: ${rule.exclusions.length ? rule.exclusions.join(' ') : 'none'}`,
    `- fail: ${example(rule.examples.fail)}`,
    `- pass: ${example(rule.examples.pass)}`,
  ].join('\n');
}
