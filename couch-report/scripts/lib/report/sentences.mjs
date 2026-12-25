import { attachParticle } from '../josa.mjs';

const TOKEN_KINDS = { m: 'metric', c: 'calculation', e: 'entity', l: 'link', q: 'quote' };

const TOKEN = /\{([mcelq]):([A-Za-z0-9_.-]+)\}/y;

export function parseSentence(text) {
  const nodes = [];
  let buffer = '';
  let i = 0;
  const fail = (message) => {
    throw Object.assign(new Error(`${message} at offset ${i}`), { offset: i });
  };
  while (i < text.length) {
    const ch = text[i];
    if (ch === '{' && text[i + 1] === '{') {
      buffer += '{';
      i += 2;
    } else if (ch === '}' && text[i + 1] === '}') {
      buffer += '}';
      i += 2;
    } else if (ch === '{') {
      TOKEN.lastIndex = i;
      const match = TOKEN.exec(text);
      if (!match) fail('invalid reference token (use {m|c|e|l|q:ID}, {{ or }})');
      if (buffer) nodes.push({ type: 'text', value: buffer });
      buffer = '';
      nodes.push({ type: TOKEN_KINDS[match[1]], id: match[2] });
      i = TOKEN.lastIndex;
    } else if (ch === '}') {
      fail("unmatched '}' (use }})");
    } else {
      buffer += ch;
      i++;
    }
  }
  if (buffer) nodes.push({ type: 'text', value: buffer });
  return nodes;
}

export const STEP_MARKER = /^(\d+)\.\s+/;
export const isStepList = (items = []) => items.length > 1 && items.every((t, i) => STEP_MARKER.exec(t)?.[1] === String(i + 1));
export const stripStep = (text) => text.replace(STEP_MARKER, '');

const ITEM_LABEL = /^((?:\{[a-z]:[^{}]+\}|[^{}:])+):\s+/;
export function splitLabel(text) {
  const match = ITEM_LABEL.exec(text);
  return match ? { label: match[1], body: text.slice(match[0].length) } : { label: null, body: text };
}

export function sentenceFields(report) {
  const fields = [];
  const add = (pointer, role, text) => {
    if (typeof text === 'string') fields.push({ pointer, role, text });
  };
  report.findings.forEach((f, i) => {
    add(`/findings/${i}/claim`, 'claim', f.claim);
    f.conditions.forEach((c, j) => add(`/findings/${i}/conditions/${j}`, 'condition', c));
    (f.items ?? []).forEach((item, j) => add(`/findings/${i}/items/${j}`, 'item', item));
  });
  report.actions.forEach((a, i) => {
    for (const key of ['do', 'target', 'obtains', 'decides', 'when', 'then']) add(`/actions/${i}/${key}`, 'action', a[key]);
    (a.items ?? []).forEach((item, j) => add(`/actions/${i}/items/${j}`, 'item', item));
    add(`/actions/${i}/effect/sentence`, 'effect', a.effect?.sentence);
    (a.conditions ?? []).forEach((c, j) => add(`/actions/${i}/conditions/${j}`, 'condition', c));
    add(`/actions/${i}/status`, 'status', a.status);
  });
  report.summaryRefs.forEach((s, i) => add(`/summaryRefs/${i}/summary`, 'summary', s.summary));
  report.sections.forEach((section, i) =>
    section.subsections.forEach((sub, j) =>
      (sub.paragraphs ?? []).forEach((paragraph, k) =>
        paragraph.forEach((sentence, n) => add(`/sections/${i}/subsections/${j}/paragraphs/${k}/${n}`, 'paragraph', sentence)),
      ),
    ),
  );
  report.tables.forEach((t, i) =>
    t.rows.forEach((r, j) => r.cells.forEach((c, k) => add(`/tables/${i}/rows/${j}/cells/${k}`, 'cell', c))),
  );
  return fields;
}

export function projectSentence(nodes, report, calculationShown) {
  const find = (collection, id) => report[collection].find((item) => item.id === id);
  const reading = (node, segment) => {
    if (node.type === 'entity') return find('entities', node.id).reading ?? segment.text;
    if (node.type === 'quote') return find('quotes', node.id)?.text ?? '';
    return segment.text ?? '';
  };
  const segments = nodes.map((node) => {
    switch (node.type) {
      case 'text':
        return { kind: 'text', text: node.value };
      case 'metric': {
        const m = find('metrics', node.id);
        return { kind: 'metric', id: node.id, text: `${m.value}${m.unit}` };
      }
      case 'calculation':
        return { kind: 'calculation', id: node.id, text: calculationShown(node.id) };
      case 'entity':
        return { kind: 'entity', id: node.id, text: find('entities', node.id).text, protected: true };
      case 'link':
        return { kind: 'link', id: node.id, text: find('sources', node.id).title };
      default:
        return { kind: 'quote', id: node.id, text: '￼' };
    }
  });
  return segments.map((segment, i) => {
    if (segment.kind !== 'text' || i === 0 || nodes[i - 1].type === 'text') return segment;
    return { ...segment, text: attachParticle(reading(nodes[i - 1], segments[i - 1]), segment.text) };
  });
}
