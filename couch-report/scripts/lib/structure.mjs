import { diagramsOf, flowProblems } from './diagram.mjs';
import { ACTION_FIELDS, stripNumbering } from './document.mjs';
import { matchPatterns, patterns, proseSentences, repetition } from './prose.mjs';
import { parseSentence } from './report.mjs';
import { normalizeDisplay, splitSentences } from './text.mjs';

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
    if (f.actionRefs.length === 0) {
      found.push({ pointer: `/findings/${i}`, message: `${f.kind} finding ${f.id} has no action`, field: 'actionRefs' });
      return;
    }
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

export function actionFields({ report, doc }) {
  if (doc) return docActionFields(doc);
  const found = [];
  const required = { direct: [], investigate: ['target', 'obtains', 'decides'], conditional: ['when', 'then'] };
  report.actions.forEach((a, i) => {
    for (const field of ['do', 'effect', 'status', ...required[a.kind]]) {
      if (a[field] === undefined) found.push({ pointer: `/actions/${i}`, message: `${a.kind} action ${a.id} lacks ${field}`, field });
    }
  });
  return found;
}

export function tableCells({ report, doc }, rule) {
  if (doc) return docTableCells(doc, rule);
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
        if (!column || cell === '') return;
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
  diagramsOf(report).forEach((d, i) => found.push(...flowProblems(d).map((p) => ({ ...p, pointer: `/diagrams/${i}${p.pointer}` }))));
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

const at = (node) => ({ line: node.line, column: node.column, astPath: node.astPath });
const headingText = (block) => (block.unit ? block.unit.text.trim() : '');

function outline(doc) {
  const h1s = [];
  const sections = [];
  const actionBlocks = [];
  let current = null;
  for (const block of doc.blocks) {
    if (block.type === 'heading' && block.depth === 1) h1s.push(block);
    else if (block.type === 'heading' && block.depth === 2) {
      current = { heading: block, subs: [] };
      sections.push(current);
    } else if (block.type === 'heading' && block.depth === 3 && current) {
      current.subs.push({ heading: block, blocks: [] });
    } else if (current?.subs.length) current.subs.at(-1).blocks.push(block);
    if (block.type === 'dl') actionBlocks.push({ block, fields: block.fields.map((f) => ({ label: f.label, text: f.units.map((u) => u.text).join(' ').trim() })) });
    if (block.type === 'list' && block.items.some((item) => item.field)) {
      const fieldItems = block.items.filter((item) => item.field);
      actionBlocks.push({ block: fieldItems[0], fields: fieldItems.map((item) => ({ label: item.field, text: item.units.map((u) => u.text).join(' ').trim() })) });
    }
  }
  return { h1s, sections, actionBlocks };
}

function findingItems(doc) {
  return doc.blocks.filter((b) => b.type === 'list' && b.zone === 'body' && !b.ordered).flatMap((b) => b.items.filter((item) => !item.field));
}

export function titleCount({ doc }) {
  const { h1s } = outline(doc);
  if (h1s.length === 1) return [];
  if (!h1s.length) return [{ line: 1, column: 1, astPath: '', message: 'document has no H1 title', field: 'title' }];
  return h1s.slice(1).map((h) => ({ ...at(h), message: `extra H1 "${headingText(h)}"; one H1 per document`, field: 'title' }));
}

export function metaLine({ doc }) {
  const index = doc.blocks.findIndex((b) => b.type === 'heading' && b.depth === 1);
  if (index < 0) return [];
  const next = doc.blocks[index + 1];
  return next?.type === 'paragraph' && next.meta ? [] : [{ ...at(doc.blocks[index]), message: 'meta line (period and scope) must follow the title', field: 'meta' }];
}

export function frontOrder({ doc }) {
  const index = doc.blocks.findIndex((b) => b.type === 'heading' && b.depth === 1);
  const start = doc.blocks[index + 1]?.meta ? index + 2 : index + 1;
  const end = doc.blocks.findIndex((b) => b.type === 'heading' && b.depth === 2);
  const front = doc.blocks.slice(start, end < 0 ? undefined : end);
  const expected = [
    (b) => b.type === 'heading' && b.depth === 3 && headingText(b) === '요약',
    (b) => b.type === 'list' && !b.ordered,
    (b) => b.type === 'heading' && b.depth === 3 && headingText(b) === '권장 조치안',
    (b) => b.type === 'list' && b.ordered,
  ];
  const labels = ['### 요약 heading', 'summary bullet list', '### 권장 조치안 heading', 'numbered recommendation list'];
  for (const [i, test] of expected.entries()) {
    const block = front[i];
    if (!block || !test(block)) {
      const where = block ?? doc.blocks[end] ?? doc.blocks[index] ?? { line: 1, column: 1, astPath: '' };
      return [{ ...at(where), message: `expected ${labels[i]} before the body sections`, field: 'order' }];
    }
  }
  return front.length > expected.length ? [{ ...at(front[expected.length]), message: 'unexpected block between recommendations and the first section', field: 'order' }] : [];
}

export function numbering({ doc }) {
  const found = [];
  outline(doc).sections.forEach((section, i) => {
    const title = headingText(section.heading);
    if (!title.startsWith(`${i + 1}. `)) found.push({ ...at(section.heading), message: `section heading must start with "${i + 1}. "`, field: 'title' });
    section.subs.forEach((sub, j) => {
      if (!headingText(sub.heading).startsWith(`${i + 1}-${j + 1}. `)) {
        found.push({ ...at(sub.heading), message: `subsection heading must start with "${i + 1}-${j + 1}. "`, field: 'title' });
      }
    });
  });
  return found;
}

function docHeadings(doc, rule) {
  const found = [];
  for (const block of doc.blocks) {
    if (block.type !== 'heading' || block.depth === 1 || !block.unit || (block.zone !== 'body' && block.zone !== 'sources')) continue;
    const title = stripNumbering(block.unit.text);
    const match = matchPatterns(rule.patterns, { role: 'heading', field: 'title', raw: title, nodes: [], text: title });
    if (match) found.push({ ...at(block), message: `heading "${title}" matches "${match[0]}"; use a topic name`, field: 'title' });
  }
  return found;
}

export function findingBullets({ doc }) {
  return doc.blocks
    .filter((b) => b.type === 'paragraph' && b.zone === 'body')
    .map((b) => ({ ...at(b), message: 'status and cause belong in finding bullets, not a paragraph', field: 'findings' }));
}

function docActionLinks(doc) {
  const found = [];
  const { actionBlocks, sections } = outline(doc);
  const ownAction = new Set(
    sections
      .flatMap((s) => s.subs)
      .filter((sub) => actionBlocks.some((a) => sub.blocks.some((b) => b === a.block || b.items?.includes(a.block))))
      .flatMap((sub) => sub.blocks.flatMap((b) => b.items ?? [])),
  );
  for (const item of findingItems(doc)) {
    const text = item.units.map((u) => u.text).join(' ');
    const link = item.links.at(-1);
    const linked = item.jump || /→\s*대응:/.test(text);
    if (!linked && ownAction.has(item)) continue;
    if (!linked || !link?.href.startsWith('#')) {
      found.push({ ...at(item), message: 'finding needs an action in its own subsection, or a "조치" chip (HTML) or "→ 대응: N-M. title" (Markdown) linking to it', field: 'link' });
      continue;
    }
    const target = doc.anchors.get(link.href.slice(1));
    if (!target) continue;
    const heading = target.block;
    const number = heading?.depth === 3 ? headingText(heading).match(/^(\d+-\d+)\. /)?.[1] : undefined;
    if (!number) {
      found.push({ ...at(link), message: `link ${link.href} does not point to an N-M subsection`, field: 'link' });
      continue;
    }
    const start = doc.blocks.indexOf(heading);
    const next = doc.blocks.findIndex((b, i) => i > start && b.type === 'heading' && b.depth <= 3);
    const inside = new Set(doc.blocks.slice(start + 1, next < 0 ? undefined : next));
    const action = actionBlocks.find((a) => inside.has(a.block) || doc.blocks.slice(start + 1, next < 0 ? undefined : next).some((b) => b.items?.includes(a.block)));
    const actionTitle = action?.fields.find((f) => f.label === '조치')?.text;
    const allowed = [headingText(heading), actionTitle && `${number}. ${actionTitle}`].filter(Boolean);
    if (!allowed.includes(link.text)) found.push({ ...at(link), message: `link text "${link.text}" must be "${allowed[0]}"`, field: 'link' });
  }
  return found;
}

function docRecommendations(doc) {
  return doc.blocks
    .filter((b) => b.type === 'list' && b.zone === 'recommend')
    .flatMap((b) => b.items)
    .filter((item) => {
      const text = item.units.map((u) => u.text).join(' ');
      return !/예상 (?:효과|절감)/.test(text) || !item.links.some((l) => l.href.startsWith('#'));
    })
    .map((item) => ({ ...at(item), message: 'recommendation needs an expected effect and a link to its detail section', field: 'effect' }));
}

function docActionFields(doc) {
  const found = [];
  const { actionBlocks, sections } = outline(doc);
  for (const { block, fields } of actionBlocks) {
    const labels = new Set(fields.map((f) => f.label));
    for (const [label, alternatives] of [['조치', ['조치']], ['예상 효과', ['예상 효과', '예상 절감']], ['현황', ['현황']]]) {
      if (!alternatives.some((a) => labels.has(a))) found.push({ ...at(block), message: `action block lacks ${label}`, field: label });
    }
    for (const label of labels) {
      if (!ACTION_FIELDS[label]) found.push({ ...at(block), message: `unknown action label ${label}`, field: label });
    }
  }
  const targets = new Set(findingItems(doc).map((item) => doc.anchors.get(item.links.at(-1)?.href.slice(1) ?? '')?.block).filter(Boolean));
  for (const sub of sections.flatMap((s) => s.subs)) {
    if (!targets.has(sub.heading)) continue;
    const hasAction = actionBlocks.some((a) => sub.blocks.includes(a.block) || sub.blocks.some((b) => b.items?.includes(a.block)));
    if (!hasAction) found.push({ ...at(sub.heading), message: 'linked subsection has no action block (조치, 예상 효과, 산정 조건, 현황)', field: 'action' });
  }
  return found;
}

function docTableCells(doc, rule) {
  const found = [];
  const number = new RegExp(rule.patterns.number);
  const sentence = new RegExp(rule.patterns.sentence);
  for (const table of doc.blocks.filter((b) => b.type === 'table')) {
    const [header, ...rows] = table.rows;
    for (const row of rows) {
      if (row.length !== header.length) found.push({ ...at(row[0] ?? table), message: `row has ${row.length} cells for ${header.length} columns`, field: 'cells' });
      for (const cell of row) {
        const ok = !cell.text || number.test(cell.text) || (cell.text.length <= rule.patterns.maxLabelLength && !sentence.test(cell.text));
        if (!ok) found.push({ ...at(cell), message: 'table cell must be a number or short label, not prose', field: 'cells' });
      }
    }
  }
  return found;
}

export function sourcesLast({ doc }) {
  const { sections } = outline(doc);
  const index = sections.findIndex((s) => s.heading.zone === 'sources');
  if (index < 0 || index === sections.length - 1) return [];
  return [{ ...at(sections[index].heading), message: 'source section must be the last section', field: 'sources' }];
}

function docSentenceBoundaries(doc) {
  const found = [];
  for (const s of doc.sentences) {
    const spans = splitSentences(s.text);
    if (spans.length > 1) found.push({ ...s.pos(spans[1].start), astPath: s.astPath, message: `${s.role} line holds ${spans.length} sentences; one sentence per line`, field: s.field });
  }
  return found;
}

function docReferenceIntegrity(doc) {
  const found = doc.links
    .filter((l) => l.href.startsWith('#') && !doc.anchors.has(l.href.slice(1)))
    .map((l) => ({ ...at(l), message: `broken anchor ${l.href}`, field: 'href' }));
  for (const d of doc.duplicateIds) found.push({ ...at(d), message: `duplicate id ${d.id}`, field: 'id' });
  return found;
}

function docProse(doc, rule, repeat) {
  const found = [];
  const seen = new Map();
  for (const s of doc.sentences) {
    const match = matchPatterns(rule.patterns, s);
    if (match) found.push({ ...s.pos(match.index), astPath: s.astPath, message: `"${match[0].trim()}" in ${s.role}`, field: s.field });
    if (!repeat || s.role === 'condition' || s.role === 'item') continue;
    const key = `${s.role}\u0000${s.text.trim()}`;
    if (seen.has(key)) found.push({ ...at(s), message: `repeats line ${seen.get(key)} in the same role`, field: s.field });
    else seen.set(key, s.line);
  }
  return found;
}
