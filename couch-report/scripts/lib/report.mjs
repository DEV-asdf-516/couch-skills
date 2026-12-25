import { readFileSync } from 'node:fs';
import Ajv2020 from 'ajv/dist/2020.js';
import { diagramsOf } from './diagram.mjs';
import { attachParticle } from './josa.mjs';
import { diagnostic } from './rules.mjs';

const schema = JSON.parse(readFileSync(new URL('../../schemas/report.schema.json', import.meta.url), 'utf8'));
let validator;

const TOKEN_KINDS = { m: 'metric', c: 'calculation', e: 'entity', l: 'link', q: 'quote' };
const TOKEN_TARGET = { metric: 'metric', calculation: 'calculation', entity: 'entity', link: 'source', quote: 'quote' };
const TOKEN = /\{([mcelq]):([A-Za-z0-9_.-]+)\}/y;

const escapeKey = (key) => key.replaceAll('~', '~0').replaceAll('/', '~1');

function parseJson(src) {
  const positions = new Map();
  let i = 0;
  const fail = (message, at = i) => {
    throw Object.assign(new Error(message), { offset: at });
  };
  const ws = () => {
    while (i < src.length && ' \t\n\r'.includes(src[i])) i++;
  };
  const string = () => {
    const start = i++;
    while (i < src.length && src[i] !== '"') i += src[i] === '\\' ? 2 : 1;
    if (i >= src.length) fail('unterminated string', start);
    i++;
    try {
      return JSON.parse(src.slice(start, i));
    } catch {
      return fail('invalid string', start);
    }
  };
  const value = (pointer, at) => {
    ws();
    positions.set(pointer, at ?? i);
    const ch = src[i];
    if (ch === '{') {
      i++;
      const obj = {};
      ws();
      if (src[i] === '}') {
        i++;
        return obj;
      }
      for (;;) {
        ws();
        if (src[i] !== '"') fail('expected property name');
        const keyAt = i;
        const key = string();
        if (Object.hasOwn(obj, key)) fail(`duplicate key "${key}"`, keyAt);
        ws();
        if (src[i] !== ':') fail("expected ':'");
        i++;
        const member = value(`${pointer}/${escapeKey(key)}`, keyAt);
        Object.defineProperty(obj, key, { value: member, enumerable: true, writable: true, configurable: true });
        ws();
        if (src[i] === ',') {
          i++;
          continue;
        }
        if (src[i] === '}') {
          i++;
          return obj;
        }
        fail("expected ',' or '}'");
      }
    }
    if (ch === '[') {
      i++;
      const arr = [];
      ws();
      if (src[i] === ']') {
        i++;
        return arr;
      }
      for (;;) {
        arr.push(value(`${pointer}/${arr.length}`));
        ws();
        if (src[i] === ',') {
          i++;
          continue;
        }
        if (src[i] === ']') {
          i++;
          return arr;
        }
        fail("expected ',' or ']'");
      }
    }
    if (ch === '"') return string();
    for (const [word, literal] of [['true', true], ['false', false], ['null', null]]) {
      if (src.startsWith(word, i)) {
        i += word.length;
        return literal;
      }
    }
    const number = /-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?/y;
    number.lastIndex = i;
    const match = number.exec(src);
    if (!match) fail(i >= src.length ? 'unexpected end of input' : `unexpected character '${ch}'`);
    i = number.lastIndex;
    return Number(match[0]);
  };

  const lineStarts = [0];
  for (let k = 0; k < src.length; k++) if (src[k] === '\n') lineStarts.push(k + 1);
  const position = (offset) => {
    let lo = 0;
    let hi = lineStarts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (lineStarts[mid] <= offset) lo = mid;
      else hi = mid - 1;
    }
    return { line: lo + 1, column: offset - lineStarts[lo] + 1 };
  };

  try {
    const result = value('');
    ws();
    if (i < src.length) fail('unexpected content after JSON value');
    const locate = (pointer) => {
      let p = pointer;
      while (!positions.has(p)) p = p.slice(0, p.lastIndexOf('/'));
      return position(positions.get(p));
    };
    return { report: result, locate };
  } catch (error) {
    if (error.offset === undefined) throw error;
    throw Object.assign(new Error(`invalid JSON: ${error.message}`), position(error.offset));
  }
}

export function loadReport(path) {
  const src = readFileSync(path, 'utf8');
  return parseJson(src.charCodeAt(0) === 0xfeff ? src.slice(1) : src);
}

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

export function validateReport(report, locate, file) {
  validator ??= new Ajv2020({ allErrors: true, strict: true, strictRequired: false }).compile(schema);
  if (!validator(report)) {
    const seen = new Set();
    const diagnostics = [];
    for (const error of validator.errors) {
      let pointer = error.instancePath;
      let field = null;
      let message = `schema: ${error.message}`;
      if (error.keyword === 'additionalProperties') {
        field = error.params.additionalProperty;
        pointer += `/${escapeKey(field)}`;
        message = `schema: unknown attribute "${field}"`;
      } else if (error.keyword === 'required') {
        field = error.params.missingProperty;
        message = `schema: missing "${field}"`;
      }
      const key = `${pointer} ${message}`;
      if (seen.has(key)) continue;
      seen.add(key);
      diagnostics.push(diagnostic('INPUT', file, { ...locate(pointer), astPath: pointer, message, field }));
    }
    return diagnostics;
  }
  const diagnostics = [];
  for (const { pointer, text } of sentenceFields(report)) {
    try {
      parseSentence(text);
    } catch (error) {
      diagnostics.push(diagnostic('INPUT', file, { ...locate(pointer), astPath: pointer, message: error.message }));
    }
  }
  return diagnostics;
}

export function openReport(file) {
  let loaded;
  try {
    loaded = loadReport(file);
  } catch (error) {
    const at = error.line === undefined ? { line: 0, column: 0 } : { line: error.line, column: error.column };
    return { diagnostics: [diagnostic('INPUT', file, { ...at, message: error.message })] };
  }
  return { ...loaded, diagnostics: validateReport(loaded.report, loaded.locate, file) };
}

const COLLECTIONS = [
  ['sources', 'source'],
  ['entities', 'entity'],
  ['metrics', 'metric'],
  ['calculations', 'calculation'],
  ['findings', 'finding'],
  ['actions', 'action'],
  ['tables', 'table'],
  ['charts', 'chart'],
  ['quotes', 'quote'],
  ['directives', 'directive'],
];

export function referenceGraph(report) {
  const ids = new Map();
  const duplicates = [];
  const refs = [];
  const declare = (id, kind, pointer) => {
    const first = ids.get(id);
    if (!first) return ids.set(id, { kind, pointer, kinds: [kind] });
    duplicates.push({ id, pointer, first });
    first.kinds.push(kind);
  };
  const ref = (pointer, id, kinds) => {
    if (id !== undefined) refs.push({ pointer, id, kinds });
  };
  const refList = (pointer, list, kinds) => (list ?? []).forEach((id, i) => ref(`${pointer}/${i}`, id, kinds));

  for (const [collection, kind] of COLLECTIONS) {
    report[collection].forEach((item, i) => declare(item.id, kind, `/${collection}/${i}`));
  }
  diagramsOf(report).forEach((d, i) => declare(d.id, 'diagram', `/diagrams/${i}`));
  (report.images ?? []).forEach((img, i) => declare(img.id, 'image', `/images/${i}`));
  report.sections.forEach((s, i) => {
    declare(s.id, 'section', `/sections/${i}`);
    s.subsections.forEach((sub, j) => {
      const p = `/sections/${i}/subsections/${j}`;
      declare(sub.id, 'subsection', p);
      refList(`${p}/findingRefs`, sub.findingRefs, ['finding']);
      ref(`${p}/actionRef`, sub.actionRef, ['action']);
      refList(`${p}/tableRefs`, sub.tableRefs, ['table']);
      refList(`${p}/chartRefs`, sub.chartRefs, ['chart']);
      refList(`${p}/diagramRefs`, sub.diagramRefs, ['diagram']);
      refList(`${p}/imageRefs`, sub.imageRefs, ['image']);
    });
  });

  report.entities.forEach((e, i) => ref(`/entities/${i}/sourceRef`, e.sourceRef, ['source']));
  const partOf = new Map();
  report.metrics.forEach((m, i) => {
    ref(`/metrics/${i}/subject`, m.subject, ['entity']);
    ref(`/metrics/${i}/sourceRef`, m.sourceRef, ['source']);
    ref(`/metrics/${i}/partOf`, m.partOf, ['metric']);
    if (m.partOf !== undefined) partOf.set(m.id, { to: [m.partOf], pointer: `/metrics/${i}/partOf` });
  });
  const calcDeps = new Map();
  report.calculations.forEach((c, i) => {
    const deps = [];
    const walk = (node, pointer) => {
      for (const key of ['inputs', 'weights']) {
        (node[key] ?? []).forEach((operand, j) => {
          if (typeof operand === 'string') {
            ref(`${pointer}/${key}/${j}`, operand, ['metric', 'calculation']);
            deps.push(operand);
          } else walk(operand, `${pointer}/${key}/${j}`);
        });
      }
    };
    walk(c, `/calculations/${i}`);
    calcDeps.set(c.id, { to: deps, pointer: `/calculations/${i}` });
  });
  report.findings.forEach((f, i) => {
    refList(`/findings/${i}/evidenceRefs`, f.evidenceRefs, ['metric', 'calculation', 'source', 'quote']);
    refList(`/findings/${i}/actionRefs`, f.actionRefs, ['action']);
  });
  report.actions.forEach((a, i) => {
    refList(`/actions/${i}/findingRefs`, a.findingRefs, ['finding']);
    refList(`/actions/${i}/entityRefs`, a.entityRefs, ['entity']);
  });
  report.summaryRefs.forEach((s, i) => ref(`/summaryRefs/${i}/ref`, s.ref, ['finding', 'metric']));
  refList('/recommendationRefs', report.recommendationRefs, ['action']);
  for (const collection of ['tables', 'charts']) {
    report[collection].forEach((t, i) => {
      refList(`/${collection}/${i}/findingRefs`, t.findingRefs, ['finding']);
      refList(`/${collection}/${i}/actionRefs`, t.actionRefs, ['action']);
    });
  }
  report.charts.forEach((c, i) =>
    c.items.forEach((item, j) => ref(`/charts/${i}/items/${j}/metricRef`, item.metricRef, ['metric', 'calculation'])),
  );
  diagramsOf(report).forEach((d, i) => {
    refList(`/diagrams/${i}/findingRefs`, d.findingRefs, ['finding']);
    refList(`/diagrams/${i}/actionRefs`, d.actionRefs, ['action']);
    (d.nodes ?? []).forEach((node, j) => ref(`/diagrams/${i}/nodes/${j}/entityRef`, node.entityRef, ['entity']));
  });
  (report.images ?? []).forEach((img, i) => ref(`/images/${i}/sourceRef`, img.sourceRef, ['source']));
  report.quotes.forEach((q, i) => ref(`/quotes/${i}/sourceRef`, q.sourceRef, ['source']));
  report.directives.forEach((d, i) => refList(`/directives/${i}/refs`, d.refs, null));
  for (const { pointer, text } of sentenceFields(report)) {
    for (const node of parseSentence(text)) {
      if (node.type !== 'text') ref(pointer, node.id, [TOKEN_TARGET[node.type]]);
    }
  }
  return { ids, duplicates, refs, partOf, calcDeps };
}

export function protectedFacts(report) {
  const sign = (value) => (value.startsWith('-') ? '-' : /^0(\.0+)?$/.test(value) ? '0' : '+');
  return {
    metrics: Object.fromEntries(
      report.metrics.map((m) => [
        m.id,
        { raw: m.raw, value: m.value, sign: sign(m.value), unit: m.unit, period: m.period, subject: m.subject, certainty: m.certainty },
      ]),
    ),
    entities: Object.fromEntries(report.entities.map((e) => [e.id, e.text])),
    findings: Object.fromEntries(report.findings.map((f) => [f.id, { certainty: f.certainty, conditions: [...f.conditions] }])),
  };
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
