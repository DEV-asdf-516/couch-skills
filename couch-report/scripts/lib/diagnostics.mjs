const MAX_LINES = 80;

export function diagnostic(ruleId, file, { line = 0, column = 0, astPath = '', message, field = null, severity = 'error' }) {
  return { ruleId, severity, file, line, column, astPath, message, field };
}

export function toDiagnostic(rule, context, found) {
  const at = found.line === undefined ? context.locate(found.pointer) : { line: found.line, column: found.column };
  return diagnostic(rule.id, context.file, {
    ...at,
    astPath: found.astPath ?? found.pointer,
    message: found.message,
    field: found.field ?? null,
    severity: rule.severity,
  });
}

export function sortDiagnostics(diagnostics) {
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
  if (command === 'export' && status === 'ok') for (const path of result.outputs ?? []) lines.push('output: ' + path);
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
