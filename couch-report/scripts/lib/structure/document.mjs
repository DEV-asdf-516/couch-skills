import { ACTION_FIELDS, stripNumbering } from '../document.mjs';
import { SOURCES_HEADING } from '../document/model.mjs';
import { matchPatterns } from '../prose.mjs';
import { splitSentences } from '../text.mjs';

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

export function frontOrder({ doc, summaryWaived }) {
  const index = doc.blocks.findIndex((b) => b.type === 'heading' && b.depth === 1);
  const start = doc.blocks[index + 1]?.meta ? index + 2 : index + 1;
  const end = doc.blocks.findIndex((b) => b.type === 'heading' && b.depth === 2);
  const front = doc.blocks.slice(start, end < 0 ? undefined : end);
  const lead = front[summaryWaived ? 0 : 2];
  const recommends = lead?.type === 'heading' && lead.depth === 3 && headingText(lead) === '권장 조치안';
  const expected = [
    ...(summaryWaived ? [] : [(b) => b.type === 'heading' && b.depth === 3 && headingText(b) === '요약', (b) => b.type === 'list' && !b.ordered]),
    ...(recommends ? [(b) => b.type === 'heading' && b.depth === 3 && headingText(b) === '권장 조치안', (b) => b.type === 'list' && b.ordered] : []),
  ];
  const labels = ['### 요약 heading', 'summary bullet list', '### 권장 조치안 heading', 'numbered recommendation list'].slice(summaryWaived ? 2 : 0);
  for (const [i, test] of expected.entries()) {
    const block = front[i];
    if (!block || !test(block)) {
      const where = block ?? doc.blocks[end] ?? doc.blocks[index] ?? { line: 1, column: 1, astPath: '' };
      return [{ ...at(where), message: `expected ${labels[i]} before the body sections`, field: 'order' }];
    }
  }
  return front.length > expected.length ? [{ ...at(front[expected.length]), message: 'unexpected block between the summary or recommendations and the first section', field: 'order' }] : [];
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

export function docHeadings(doc, rule) {
  const found = [];
  for (const block of doc.blocks) {
    if (block.type !== 'heading' || block.depth === 1 || !block.unit || (block.zone !== 'body' && block.zone !== 'sources')) continue;
    const title = stripNumbering(block.unit.text);
    const match = matchPatterns(rule.patterns, { role: 'heading', field: 'title', raw: title, nodes: [], text: title });
    if (match) found.push({ ...at(block), message: `heading "${title}" matches "${match[0]}"; use a topic name`, field: 'title' });
  }
  return found;
}

export function docActionLinks(doc) {
  const found = [];
  const { actionBlocks } = outline(doc);
  for (const item of findingItems(doc)) {
    const text = item.units.map((u) => u.text).join(' ');
    const link = item.links.at(-1);
    const linked = item.jump || /→\s*대응:/.test(text);
    if (!linked) continue;
    if (!link?.href.startsWith('#')) {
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

export function docRecommendations(doc) {
  return doc.blocks
    .filter((b) => b.type === 'list' && b.zone === 'recommend')
    .flatMap((b) => b.items)
    .filter((item) => {
      const text = item.units.map((u) => u.text).join(' ');
      return !/예상 (?:효과|절감)/.test(text) || !item.links.some((l) => l.href.startsWith('#'));
    })
    .map((item) => ({ ...at(item), message: 'recommendation needs an expected effect and a link to its detail section', field: 'effect' }));
}

export function docActionFields(doc, waivedActions = []) {
  const found = [];
  const { actionBlocks, sections } = outline(doc);
  for (const [i, { block, fields }] of actionBlocks.entries()) {
    const labels = new Set(fields.map((f) => f.label));
    for (const [label, alternatives] of [['조치', ['조치']], ['예상 효과', ['예상 효과', '예상 절감']], ['현황', ['현황']]]) {
      if (!waivedActions[i] && !alternatives.some((a) => labels.has(a))) found.push({ ...at(block), message: `action block lacks ${label}`, field: label });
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

export function docTableCells(doc, rule, tables) {
  const found = [];
  const number = new RegExp(rule.patterns.number);
  const sentence = new RegExp(rule.patterns.sentence);
  for (const [index, table] of doc.blocks.filter((b) => b.type === 'table').entries()) {
    const [header, ...rows] = table.rows;
    const spec = tables?.[index];
    for (const [rowIndex, row] of rows.entries()) {
      if (row.length !== header.length) found.push({ ...at(row[0] ?? table), message: `row has ${row.length} cells for ${header.length} columns`, field: 'cells' });
      for (const [k, cell] of row.entries()) {
        const column = spec?.columns[k];
        const original = spec?.rows[rowIndex]?.cells[k];
        if (column?.kind === 'text' || (column?.kind === 'label' && /^\{e:[A-Za-z0-9_.-]+\}$/.test(original))) continue;
        const ok = !cell.text || number.test(cell.text) || (cell.text.length <= rule.patterns.maxLabelLength && !sentence.test(cell.text));
        if (!ok) found.push({ ...at(cell), message: 'table cell must be a number or short label, not prose', field: 'cells' });
      }
    }
  }
  return found;
}

export function sourcesLast({ report, doc }) {
  if (!doc)
    return report.sections.flatMap((s, i) =>
      SOURCES_HEADING.test(s.title) ? [{ pointer: `/sections/${i}/title`, message: `section title "${s.title}" renders as the sources section; rename it`, field: 'title' }] : [],
    );
  const { sections } = outline(doc);
  const index = sections.findIndex((s) => s.heading.zone === 'sources');
  if (index < 0 || index === sections.length - 1) return [];
  return [{ ...at(sections[index].heading), message: 'source section must be the last section', field: 'sources' }];
}

export function docSentenceBoundaries(doc) {
  const found = [];
  for (const s of doc.sentences) {
    const spans = splitSentences(s.text);
    if (spans.length > 1) found.push({ ...s.pos(spans[1].start), astPath: s.astPath, message: `${s.role} line holds ${spans.length} sentences; one sentence per line`, field: s.field });
  }
  return found;
}

export function docReferenceIntegrity(doc) {
  const found = doc.links
    .filter((l) => l.href.startsWith('#') && !doc.anchors.has(l.href.slice(1)))
    .map((l) => ({ ...at(l), message: `broken anchor ${l.href}`, field: 'href' }));
  for (const d of doc.duplicateIds) found.push({ ...at(d), message: `duplicate id ${d.id}`, field: 'id' });
  return found;
}

export function docProse(doc, rule, repeat) {
  const found = [];
  const seen = new Map();
  for (const s of doc.sentences) {
    const match = matchPatterns(rule.patterns, s);
    if (match) found.push({ ...s.pos(match.index), astPath: s.astPath, message: `"${match[0].trim()}" in ${s.role}`, field: s.field });
    if (!repeat || ['condition', 'item', 'status'].includes(s.role)) continue;
    const key = JSON.stringify([s.role, s.text.trim(), s.protectedText]);
    if (seen.has(key)) found.push({ ...at(s), message: `repeats line ${seen.get(key)} in the same role`, field: s.field });
    else seen.set(key, s.line);
  }
  return found;
}
