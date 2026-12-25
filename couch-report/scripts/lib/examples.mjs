import baseReport from '../../rules/example-report.json' with { type: 'json' };
import { protectedFacts, referenceGraph, validateReport } from './report.mjs';
import { loadRules } from './registry.mjs';
import { sortDiagnostics, toDiagnostic } from './diagnostics.mjs';

const SENTENCE_SLOTS = {
  claim: '/findings/0/claim',
  condition: '/findings/0/conditions/-',
  action: '/actions/0/do',
  effect: '/actions/0/effect/sentence',
  status: '/actions/0/status',
  summary: '/summaryRefs/0/summary',
  heading: '/sections/0/subsections/0/title',
};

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
    const report = applySet(structuredClone(baseReport), example.value.set);
    const before = example.value.before ? applySet(structuredClone(baseReport), example.value.before) : report;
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
