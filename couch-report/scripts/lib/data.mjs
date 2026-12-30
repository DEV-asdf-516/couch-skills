import { createHash } from 'node:crypto';
import { existsSync, readFileSync } from 'node:fs';
import { dirname, resolve } from 'node:path';
import { add, div, equal, isZero, mul, parseDecimal, roundDecimal, sub } from './decimal.mjs';
import { isStepList, parseSentence, sentenceFields, stripStep } from './report.mjs';

const HUNDRED = parseDecimal('100');
const PAIR_OPS = new Set(['sub', 'div', 'ratio', 'pctChange']);
const CERTAINTY_RANK = { unverified: 0, conditional: 1, estimated: 2, observed: 3 };
const metricFact = (m) => [m.raw, m.value, m.unit, m.period, m.subject].join('\u0000');

function evaluator(report) {
  const metrics = new Map(report.metrics.map((m) => [m.id, m]));
  const calculations = new Map(report.calculations.map((c, i) => [c.id, { calc: c, pointer: `/calculations/${i}` }]));
  const memo = new Map();
  const metas = new WeakMap();

  const operand = (input, pointer, problems) => {
    if (typeof input !== 'string') {
      const value = node(input, pointer, problems);
      return { value, meta: metas.get(input) ?? {} };
    }
    if (metrics.has(input)) {
      const m = metrics.get(input);
      return { value: parseDecimal(m.value), meta: { id: m.id, unit: m.unit, period: m.period, subject: m.subject, additive: m.additive, partOf: m.partOf } };
    }
    if (calculations.has(input)) {
      const { calc } = calculations.get(input);
      return { value: calculate(input).value, meta: { ...metas.get(calc), unit: calc.unit } };
    }
    return { value: null, meta: {} };
  };

  const compatible = (n, items, pointer, problems) => {
    const [first, ...rest] = items.map((item) => item.meta);
    for (const other of rest) {
      const differs = (key) => first[key] !== undefined && other[key] !== undefined && first[key] !== other[key];
      if (n.op !== 'ratio' && differs('unit')) problems.push({ pointer, message: `${n.op} mixes units ${first.unit} and ${other.unit}` });
      if ((n.op === 'ratio' || n.axis !== 'period') && differs('period')) {
        problems.push({ pointer, message: `${n.op} mixes periods ${first.period} and ${other.period}${n.op === 'ratio' ? '' : ' without axis period'}` });
      }
      if (n.op !== 'ratio' && n.axis !== 'group' && differs('subject')) {
        problems.push({ pointer, message: `${n.op} mixes subjects ${first.subject} and ${other.subject} without axis group` });
      }
    }
  };

  const overlap = (items, pointer, problems) => {
    const ids = items.map((item) => item.meta.id).filter(Boolean);
    const seen = new Set();
    for (const item of items) {
      if (item.meta.additive === false) problems.push({ pointer, message: `sum over non-additive metric ${item.meta.id}` });
      if (!item.meta.id) continue;
      if (seen.has(item.meta.id)) problems.push({ pointer, message: `double count: ${item.meta.id} appears twice` });
      seen.add(item.meta.id);
      const chain = new Set();
      for (let parent = metrics.get(item.meta.id).partOf; parent && !chain.has(parent); parent = metrics.get(parent)?.partOf) {
        chain.add(parent);
        if (ids.includes(parent)) problems.push({ pointer, message: `double count: ${item.meta.id} is part of ${parent}` });
      }
    }
  };

  function node(n, pointer, problems) {
    const items = n.inputs.map((input, j) => operand(input, `${pointer}/inputs/${j}`, problems));
    const weights = (n.weights ?? []).map((input, j) => operand(input, `${pointer}/weights/${j}`, problems));
    if (PAIR_OPS.has(n.op) && items.length !== 2) problems.push({ pointer, message: `${n.op} needs exactly two inputs` });
    const shared = (key) => {
      const known = new Set(items.map((item) => item.meta[key]).filter((v) => v !== undefined));
      return known.size === 1 ? [...known][0] : undefined;
    };
    const sameUnitOps = ['add', 'sub', 'sum', 'mean'];
    metas.set(n, { unit: n.unit ?? (sameUnitOps.includes(n.op) ? shared('unit') : undefined), period: n.axis === 'period' ? undefined : shared('period'), subject: n.axis === 'group' ? undefined : shared('subject') });
    if (n.op !== 'mul' && n.op !== 'div') compatible(n, items, pointer, problems);
    if (n.op === 'sum') overlap(items, pointer, problems);
    if (n.op === 'mean' && n.weights && weights.length !== items.length) {
      problems.push({ pointer, message: `weighted mean has ${weights.length} weights for ${items.length} inputs` });
    }
    const values = items.map((item) => item.value);
    const weightValues = weights.map((item) => item.value);
    if ([...values, ...weightValues].includes(null) || problems.length) return null;
    const total = (list) => list.reduce(add);
    const nonZero = (value, what) => {
      if (isZero(value)) problems.push({ pointer, message: `${n.op} has a zero ${what}` });
      return !isZero(value);
    };
    switch (n.op) {
      case 'add':
      case 'sum':
        return total(values);
      case 'sub':
        return sub(values[0], values[1]);
      case 'mul':
        return values.reduce(mul);
      case 'div':
      case 'ratio':
        return nonZero(values[1], 'denominator') ? div(values[0], values[1]) : null;
      case 'pctChange':
        return nonZero(values[0], 'base value') ? mul(div(sub(values[1], values[0]), values[0]), HUNDRED) : null;
      default: {
        if (!n.weights) return div(total(values), parseDecimal(String(values.length)));
        const weightSum = total(weightValues);
        return nonZero(weightSum, 'weight sum') ? div(total(values.map((v, i) => mul(v, weightValues[i]))), weightSum) : null;
      }
    }
  }

  function calculate(id) {
    if (memo.has(id)) return memo.get(id);
    memo.set(id, { value: null, problems: [] });
    const { calc, pointer } = calculations.get(id);
    const problems = [];
    const result = { value: node(calc, pointer, problems), problems };
    memo.set(id, result);
    return result;
  }

  return calculate;
}

export function evaluateCalculation(report, calcId) {
  const calc = report.calculations.find((c) => c.id === calcId);
  const { value, problems } = evaluator(report)(calcId);
  if (value === null) return { value: null, unit: calc.unit, shown: null, problems };
  const rounded = roundDecimal(value, calc.round.places, calc.round.mode);
  const magnitude = calc.display === 'abs' ? rounded.replace(/^-/, '') : rounded;
  return { value: rounded, unit: calc.unit, shown: `${magnitude}${calc.unit}`, problems };
}

export function preservation({ report, baseline }) {
  const found = [];
  const current = new Map(report.metrics.map((m, i) => [m.id, { m, i }]));
  const facts = new Set(report.metrics.map(metricFact));
  for (const [id, before] of Object.entries(baseline.metrics)) {
    if (facts.has(metricFact(before))) continue;
    const now = current.get(id);
    if (!now) {
      found.push({ pointer: '/metrics', message: `protected metric ${id} (${before.raw}) was removed`, field: 'metrics' });
      continue;
    }
    const sign = now.m.value.startsWith('-') ? '-' : /^0(\.0+)?$/.test(now.m.value) ? '0' : '+';
    for (const key of ['raw', 'value', 'unit', 'period', 'subject']) {
      if (now.m[key] !== before[key]) found.push({ pointer: `/metrics/${now.i}/${key}`, message: `protected ${key} of ${id} changed from ${before[key]} to ${now.m[key]}`, field: key });
    }
    if (sign !== before.sign) found.push({ pointer: `/metrics/${now.i}/value`, message: `sign of ${id} changed`, field: 'value' });
  }
  const texts = new Set(report.entities.map((e) => e.text));
  for (const [id, text] of Object.entries(baseline.entities)) {
    if (texts.has(text)) continue;
    const index = report.entities.findIndex((e) => e.id === id);
    found.push(
      index < 0
        ? { pointer: '/entities', message: `protected entity ${id} (${text}) was removed`, field: 'entities' }
        : { pointer: `/entities/${index}/text`, message: `protected name of ${id} changed from ${text}`, field: 'text' },
    );
  }
  const findingIds = new Set(report.findings.map((f) => f.id));
  for (const id of Object.keys(baseline.findings)) {
    if (!findingIds.has(id)) found.push({ pointer: '/findings', message: `protected finding ${id} was removed`, field: 'findings' });
  }
  return found;
}

export function registration({ report, graph }) {
  const found = [];
  const names = [...report.entities].sort((a, b) => b.text.length - a.text.length);
  const stepOwners = new Set(['findings', 'actions'].flatMap((key) => report[key].flatMap((x, i) => (isStepList(x.items) ? [`/${key}/${i}/items/`] : []))));
  for (const { pointer, role, text } of sentenceFields(report)) {
    if (role === 'cell') continue;
    const stepped = role === 'item' && stepOwners.has(pointer.slice(0, pointer.lastIndexOf('/') + 1));
    for (const node of parseSentence(stepped ? stripStep(text) : text)) {
      if (node.type !== 'text') continue;
      const field = pointer.split('/').findLast(k => !/^\d+$/.test(k));
      if (/\p{Nd}/u.test(node.value)) found.push({ pointer, message: `number typed as text in "${node.value.trim()}"; use {m:ID} or {c:ID} for a value, {e:ID} for a model or version`, field });
      const entity = names.find(n => node.value.includes(n.text));
      if (entity) found.push({ pointer, message: `entity name "${entity.text}" typed as text; use {e:${entity.id}}`, field });
    }
  }
  report.metrics.forEach((m, i) => {
    if (m.from === undefined && m.sourceRef === undefined) found.push({ pointer: `/metrics/${i}`, message: `metric ${m.id} has neither sourceRef nor from`, field: 'sourceRef' });
    if (m.from !== undefined && graph.ids.get(m.from)?.kinds.includes('calculation') !== true) {
      found.push({ pointer: `/metrics/${i}/from`, message: `metric ${m.id} comes from unknown calculation ${m.from}`, field: 'from' });
    }
  });
  for (const { pointer, id, kinds } of graph.refs) {
    if (pointer.startsWith('/calculations/') && kinds?.includes('calculation') && !graph.ids.has(id)) {
      found.push({ pointer, message: `calculation input ${id} is not a registered metric or calculation`, field: 'inputs' });
    }
  }
  return found;
}

export function calculations({ report }) {
  const found = [];
  const calculate = evaluator(report);
  for (const calc of report.calculations) found.push(...calculate(calc.id).problems.map((p) => ({ ...p, field: 'inputs' })));
  report.metrics.forEach((m, i) => {
    if (!report.calculations.some((c) => c.id === m.from)) return;
    const result = evaluateCalculation(report, m.from);
    if (result.value === null) return;
    if (!equal(parseDecimal(result.value), parseDecimal(m.value)) || result.unit !== m.unit) {
      found.push({ pointer: `/metrics/${i}/value`, message: `metric ${m.id} shows ${m.value}${m.unit} but ${m.from} gives ${result.value}${result.unit}`, field: 'value' });
    }
  });
  return found;
}

export function consistency({ report }) {
  const found = [];
  report.tables.forEach((t, i) =>
    t.rows.forEach((row, j) =>
      row.cells.forEach((cell, k) => {
        if (parseSentence(cell).some((n) => n.type === 'text' && /\p{Nd}/u.test(n.value))) {
          found.push({ pointer: `/tables/${i}/rows/${j}/cells/${k}`, message: `table cell holds the literal number "${cell}". Use {m:ID} or {c:ID} for a value, {e:ID} for a model or version`, field: 'cells' });
        }
      }),
    ),
  );
  const seen = new Map();
  report.metrics.forEach((m, i) => {
    const key = [m.subject, m.period, m.unit].join('\u0000');
    const first = seen.get(key);
    if (!first) return seen.set(key, m);
    if (!equal(parseDecimal(first.value), parseDecimal(m.value))) {
      found.push({ pointer: `/metrics/${i}/value`, message: `metric ${m.id} conflicts with ${first.id} for the same subject, period and unit`, field: 'value' });
    }
  });
  return found;
}

export function certainty({ report, baseline }) {
  const found = [];
  report.findings.forEach((f, i) => {
    const before = baseline.findings[f.id];
    if (!before) return;
    if (CERTAINTY_RANK[f.certainty] > CERTAINTY_RANK[before.certainty]) {
      found.push({ pointer: `/findings/${i}/certainty`, message: `finding ${f.id} certainty moved from ${before.certainty} to ${f.certainty}`, field: 'certainty' });
    }
    for (const condition of before.conditions) {
      if (!f.conditions.includes(condition)) found.push({ pointer: `/findings/${i}/conditions`, message: `finding ${f.id} lost condition "${condition}"`, field: 'conditions' });
    }
  });
  for (const [id, before] of Object.entries(baseline.metrics)) {
    const holders = report.metrics.flatMap((m, i) => (m.id === id || metricFact(m) === metricFact(before) ? [i] : []));
    for (const i of holders) {
      const m = report.metrics[i];
      if (CERTAINTY_RANK[m.certainty] > CERTAINTY_RANK[before.certainty]) {
        found.push({ pointer: `/metrics/${i}/certainty`, message: `metric ${m.id} certainty moved from ${before.certainty} to ${m.certainty}`, field: 'certainty' });
      }
    }
  }
  return found;
}

export function sources({ report, file }) {
  const found = [];
  const dir = dirname(resolve(file));
  const byId = new Map(report.sources.map((s) => [s.id, s]));
  const lineCount = (s) => {
    const local = s.snapshot ?? s.file;
    const path = local && resolve(dir, local);
    return path && existsSync(path) ? readFileSync(path, 'utf8').replace(/\n$/, '').split('\n').length : null;
  };
  const checkLocator = (locator, source, pointer) => {
    const match = /^(?:line|lines|row|rows) (\d+)(?:-(\d+))?$/.exec(locator ?? '');
    const lines = match && lineCount(source);
    if (lines !== null && lines !== undefined && Number(match[2] ?? match[1]) > lines) {
      found.push({ pointer, message: `locator "${locator}" is outside ${source.snapshot ?? source.file} (${lines} lines)`, field: 'locator' });
    }
  };
  report.sources.forEach((s, i) => {
    const pointer = `/sources/${i}`;
    if (s.url !== undefined && !URL.canParse(s.url)) found.push({ pointer: `${pointer}/url`, message: `malformed URL ${s.url}`, field: 'url' });
    if (s.snapshot !== undefined && !existsSync(resolve(dir, s.snapshot))) {
      found.push({ pointer: `${pointer}/snapshot`, message: `snapshot file ${s.snapshot} not found`, field: 'snapshot' });
    } else if (s.sha256 !== undefined) {
      const path = resolve(dir, s.snapshot ?? s.file ?? '');
      if (s.snapshot === undefined && (s.file === undefined || !existsSync(path))) {
        found.push({ pointer: `${pointer}/sha256`, message: `no local file to verify sha256 of ${s.id}`, field: 'sha256' });
      } else if (createHash('sha256').update(readFileSync(path)).digest('hex') !== s.sha256) {
        found.push({ pointer: `${pointer}/sha256`, message: `sha256 of ${s.snapshot ?? s.file} does not match`, field: 'sha256' });
      }
    }
    checkLocator(s.locator, s, `${pointer}/locator`);
  });
  const refs = [
    ...report.metrics.map((m, i) => [m.sourceRef, `/metrics/${i}`, m.locator]),
    ...report.entities.map((e, i) => [e.sourceRef, `/entities/${i}`, e.locator]),
    ...report.quotes.map((q, i) => [q.sourceRef, `/quotes/${i}`, q.locator]),
  ];
  for (const [id, pointer, locator] of refs) {
    if (id === undefined) continue;
    if (!byId.has(id)) found.push({ pointer: `${pointer}/sourceRef`, message: `unknown source ${id}`, field: 'sourceRef' });
    else checkLocator(locator, byId.get(id), `${pointer}/locator`);
  }
  return found;
}
