import { evaluateCalculation } from './data.mjs';
import { parseSentence, projectSentence, sentenceFields } from './report.mjs';
import { normalizeDisplay } from './text.mjs';

const MASKED = new Set(['entity', 'link', 'quote']);
const PLACEHOLDER = '\uFFFC';
const TOKEN_LETTER = { metric: 'm', calculation: 'c', entity: 'e', link: 'l', quote: 'q' };
const VALUE_TOKEN = /\{[mc]:[A-Za-z0-9_.-]+\}/;

const UNLESS = {
  inConditionField: (s) => s.role === 'condition' || s.field === 'when',
  conditionalAction: (s) => s.action?.kind === 'conditional' && ['do', 'when', 'then'].includes(s.field),
  hasSourceRef: (s) => s.nodes.some((n) => n.type === 'quote'),
  sharedRefSummary: (s) => s.role === 'summary',
  chartAltText: (s) => s.role === 'alt',
  contrastWithRefs: (s, match) => {
    const at = s.raw.indexOf(match[0]);
    return at >= 0 && VALUE_TOKEN.test(s.raw.slice(0, at)) && VALUE_TOKEN.test(s.raw.slice(at + match[0].length));
  },
};

export function proseSentences(report) {
  const shown = (id) => evaluateCalculation(report, id).shown ?? PLACEHOLDER;
  const known = { metric: report.metrics, calculation: report.calculations, entity: report.entities, link: report.sources, quote: report.quotes };
  const resolvable = (node) => node.type === 'text' || known[node.type].some((item) => item.id === node.id);
  return sentenceFields(report).flatMap(({ pointer, role, text }) => {
    const nodes = parseSentence(text);
    if (!nodes.every(resolvable)) return [];
    const segments = projectSentence(nodes, report, shown);
    const display = segments.map((segment) => (MASKED.has(segment.kind) ? PLACEHOLDER : segment.text)).join('');
    const raw = segments.map((segment) => (segment.kind === 'text' ? segment.text.replace(/[{}]/g, '$&$&') : `{${TOKEN_LETTER[segment.kind]}:${segment.id}}`)).join('');
    const keys = pointer.split('/');
    return [
      {
        pointer,
        role,
        field: keys.findLast((k) => !/^\d+$/.test(k)),
        action: keys[1] === 'actions' ? report.actions[Number(keys[2])] : undefined,
        raw,
        nodes,
        text: normalizeDisplay(display).text,
      },
    ];
  });
}

export function matchPatterns(patterns, sentence) {
  for (const pattern of patterns) {
    if (pattern.roles && !pattern.roles.includes(sentence.role)) continue;
    const match = new RegExp(pattern.re, pattern.flags ?? 'u').exec(sentence.text);
    if (!match) continue;
    const excluded = (pattern.unless ?? []).some((name) => {
      if (!UNLESS[name]) throw new Error(`unknown exclusion "${name}"`);
      return UNLESS[name](sentence, match);
    });
    if (!excluded) return match;
  }
  return null;
}

const finding = (s, match) => ({ pointer: s.pointer, message: `"${match[0].trim()}" in ${s.role}`, field: s.field });

export function patterns({ report }, rule) {
  const found = [];
  for (const sentence of proseSentences(report)) {
    const match = matchPatterns(rule.patterns, sentence);
    if (match) found.push(finding(sentence, match));
  }
  return found;
}

export function repetition({ report }, rule) {
  const found = [];
  const texts = new Map();
  const refs = new Map();
  for (const sentence of proseSentences(report)) {
    const match = matchPatterns(rule.patterns, sentence);
    if (match) found.push(finding(sentence, match));
    if (['condition', 'item', 'cell', 'status'].includes(sentence.role)) continue;
    const protectedRefs = sentence.nodes.filter(n => MASKED.has(n.type)).map(n => [n.type, n.id]);
    const textKey = JSON.stringify([sentence.role, sentence.text, protectedRefs]);
    const values = sentence.nodes
      .filter((n) => n.type === 'metric' || n.type === 'calculation')
      .map((n) => n.id)
      .sort()
      .join(',');
    const refKey = `${sentence.role}\u0000${values}`;
    if (texts.has(textKey)) {
      found.push({ pointer: sentence.pointer, message: `repeats ${texts.get(textKey)} in the same role`, field: sentence.field });
    } else if (values && refs.has(refKey)) {
      found.push({ pointer: sentence.pointer, message: `restates the values of ${refs.get(refKey)} in the same role`, field: sentence.field });
    }
    if (!texts.has(textKey)) texts.set(textKey, sentence.pointer);
    if (values && !refs.has(refKey)) refs.set(refKey, sentence.pointer);
  }
  return found;
}
