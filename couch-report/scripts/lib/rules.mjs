import { loadRules } from './registry.mjs';
import { diagnostic, toDiagnostic } from './diagnostics.mjs';

export { SHARED_PROSE, loadRules } from './registry.mjs';
export { runExample } from './examples.mjs';
export { diagnostic, formatResult, makeResult, ruleBlock } from './diagnostics.mjs';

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
