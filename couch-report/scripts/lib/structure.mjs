import { diagramsOf, flowProblems } from './diagram.mjs';
import { matchPatterns, patterns, proseSentences, repetition } from './prose.mjs';
import { parseSentence } from './report.mjs';
import { normalizeDisplay, splitSentences } from './text.mjs';
import { docActionFields, docActionLinks, docHeadings, docProse, docRecommendations, docReferenceIntegrity, docSentenceBoundaries, docTableCells } from './structure/document.mjs';

export { frontOrder, numbering, sourcesLast, titleCount } from './structure/document.mjs';

const resolved = (graph, id, kind) => graph.ids.get(id)?.kinds.includes(kind) ?? false;

function placements(report) {
  const byAction = new Map();
  report.sections.forEach((s, i) =>
    s.subsections.forEach((sub, j) => {
      if (sub.actionRef === undefined) return;
      const list = byAction.get(sub.actionRef) ?? [];
      list.push(`/sections/${i}/subsections/${j}/actionRef`);
      byAction.set(sub.actionRef, list);
    }),
  );
  return byAction;
}

export function findingActions({ report, graph }) {
  const found = [];
  const actions = new Map(report.actions.map((a) => [a.id, a]));
  report.findings.forEach((f, i) => {
    f.actionRefs.forEach((id, j) => {
      if (!resolved(graph, id, 'action')) return;
      if (!actions.get(id).findingRefs.includes(f.id)) {
        found.push({
          pointer: `/findings/${i}/actionRefs/${j}`,
          message: `action ${id} does not name finding ${f.id} in findingRefs`,
          field: 'actionRefs',
        });
      }
    });
  });
  report.actions.forEach((a, i) => {
    for (const field of ['findingRefs', 'entityRefs']) {
      if (a[field].length === 0) found.push({ pointer: `/actions/${i}`, message: `action ${a.id} names no target in ${field}`, field });
    }
  });
  return found;
}

export function actionLinks({ report, graph, doc }) {
  if (doc) return docActionLinks(doc);
  const found = [];
  const placed = placements(report);
  for (const [id, pointers] of placed) {
    for (const pointer of pointers.slice(1)) {
      found.push({ pointer, message: `action ${id} is already the action of another subsection`, field: 'actionRef' });
    }
  }
  report.findings.forEach((f, i) =>
    f.actionRefs.forEach((id, j) => {
      if (resolved(graph, id, 'action') && !placed.has(id)) {
        found.push({
          pointer: `/findings/${i}/actionRefs/${j}`,
          message: `link target missing: action ${id} is not the actionRef of any subsection`,
          field: 'actionRef',
        });
      }
    }),
  );
  return found;
}

export function recommendations({ report, graph, doc }) {
  if (doc) return docRecommendations(doc);
  const found = [];
  const placed = placements(report);
  const actions = new Map(report.actions.map((a) => [a.id, a]));
  report.recommendationRefs.forEach((id, i) => {
    if (!resolved(graph, id, 'action')) return;
    const pointer = `/recommendationRefs/${i}`;
    if (actions.get(id).effect === undefined) found.push({ pointer, message: `recommended action ${id} has no expected effect`, field: 'effect' });
    if (!placed.has(id)) found.push({ pointer, message: `recommended action ${id} has no detail subsection`, field: 'actionRef' });
  });
  return found;
}

export function actionFields({ report, doc, waivedActions }) {
  if (doc) return docActionFields(doc, waivedActions);
  const found = [];
  const required = { direct: [], investigate: ['target', 'obtains', 'decides'], conditional: ['when', 'then'] };
  report.actions.forEach((a, i) => {
    for (const field of ['do', 'effect', 'status', ...required[a.kind]]) {
      if (a[field] === undefined) found.push({ pointer: `/actions/${i}`, message: `${a.kind} action ${a.id} lacks ${field}`, field });
    }
  });
  return found;
}

export function tableCells({ report, doc, tables }, rule) {
  if (doc) return docTableCells(doc, rule, tables);
  const found = [];
  const number = new RegExp(rule.patterns.number);
  const sentence = new RegExp(rule.patterns.sentence);
  report.tables.forEach((t, i) =>
    t.rows.forEach((row, j) => {
      const rowPointer = `/tables/${i}/rows/${j}`;
      if (row.cells.length !== t.columns.length) {
        found.push({
          pointer: `${rowPointer}/cells`,
          message: `row ${row.id} has ${row.cells.length} cells for ${t.columns.length} columns`,
          field: 'cells',
        });
      }
      row.cells.forEach((cell, k) => {
        const column = t.columns[k];
        if (!column || cell === '' || column.kind === 'text') return;
        const nodes = parseSentence(cell);
        const only = nodes.length === 1 ? nodes[0] : null;
        const isValue = only && (['metric', 'calculation'].includes(only.type) || (only.type === 'text' && number.test(only.value)));
        const isLabel =
          only && (only.type === 'entity' || (only.type === 'text' && only.value.length <= rule.patterns.maxLabelLength && !sentence.test(only.value)));
        const ok = column.kind === 'metric' ? isValue : isValue || isLabel;
        if (!ok) {
          found.push({
            pointer: `${rowPointer}/cells/${k}`,
            message:
              column.kind === 'metric'
                ? `cell in metric column ${column.id} must be one number or metric reference`
                : `cell in column ${column.id} must be a number, metric reference or short label`,
            field: 'cells',
          });
        }
      });
    }),
  );
  return found;
}

function cycles(edges, label) {
  const found = [];
  const state = new Map();
  const visit = (id) => {
    state.set(id, 'open');
    for (const next of edges.get(id)?.to ?? []) {
      if (state.get(next) === 'open') {
        found.push({ pointer: edges.get(id).pointer, message: `cyclic ${label}: ${id} -> ${next}`, field: label });
      } else if (!state.has(next) && edges.has(next)) visit(next);
    }
    state.set(id, 'done');
  };
  for (const id of edges.keys()) if (!state.has(id)) visit(id);
  return found;
}

export function referenceIntegrity({ report, graph, doc }) {
  if (doc) return docReferenceIntegrity(doc);
  const found = [];
  for (const { id, pointer, first } of graph.duplicates) {
    found.push({ pointer: `${pointer}/id`, message: `duplicate ID ${id} (first at ${first.pointer})`, field: 'id' });
  }
  for (const { pointer, id, kinds } of graph.refs) {
    const target = graph.ids.get(id);
    if (!target) found.push({ pointer, message: `dangling reference ${id}`, field: pointer.split('/').findLast((k) => !/^\d+$/.test(k)) });
    else if (kinds && !kinds.some((kind) => target.kinds.includes(kind))) {
      found.push({ pointer, message: `reference ${id} is a ${target.kinds.join(' and ')}, expected ${kinds.join(' or ')}`, field: pointer.split('/').findLast((k) => !/^\d+$/.test(k)) });
    }
  }
  found.push(...cycles(graph.partOf, 'partOf'), ...cycles(graph.calcDeps, 'calculation'));
  diagramsOf(report).forEach((d, i) => d.kind !== 'mermaid' && found.push(...flowProblems(d).map((p) => ({ ...p, pointer: `/diagrams/${i}${p.pointer}` }))));
  return found;
}

export function headings({ report, doc }, rule) {
  if (doc) return docHeadings(doc, rule);
  const found = [];
  const check = (pointer, title) => {
    const match = matchPatterns(rule.patterns, { pointer, role: 'heading', field: 'title', raw: title, nodes: [], text: normalizeDisplay(title).text });
    if (match) found.push({ pointer, message: `heading "${title}" matches "${match[0]}"; use a topic name`, field: 'title' });
  };
  report.sections.forEach((s, i) => {
    check(`/sections/${i}/title`, s.title);
    s.subsections.forEach((sub, j) => check(`/sections/${i}/subsections/${j}/title`, sub.title));
  });
  return found;
}

export function sentenceBoundaries({ report, doc }) {
  if (doc) return docSentenceBoundaries(doc);
  return proseSentences(report)
    .filter((s) => s.role !== 'cell' && splitSentences(s.text).length > 1)
    .map((s) => ({ pointer: s.pointer, message: `${s.role} holds ${splitSentences(s.text).length} sentences; one sentence per element`, field: s.field }));
}

export function prosePatterns(context, rule) {
  return context.doc ? docProse(context.doc, rule, false) : patterns(context, rule);
}

export function proseRepetition(context, rule) {
  return context.doc ? docProse(context.doc, rule, true) : repetition(context, rule);
}
