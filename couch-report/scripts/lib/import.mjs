import { createHash } from 'node:crypto';
import { basename, resolve } from 'node:path';
import { ACTION_FIELDS, stripNumbering } from './document.mjs';
import { diagnostic } from './rules.mjs';
import { splitSentences } from './text.mjs';

const NUMBER = /[-+]?\p{Nd}[\p{Nd},]*(?:\.\p{Nd}+)?(?:\s?(?:%|ms|s|초|분|시간|일|주|개월|년|건|개|명|회|배|원|만원|억원|[KMGT]i?B))?/gu;
const PLACEHOLDER = /￼/g;
const SOURCE_ID = 'src-import';

export function importDocument(doc, sourcePath) {
  const diagnostics = [];
  const metrics = [];
  const skip = (node, what) => diagnostics.push(diagnostic('INPUT', sourcePath, { line: node.line, column: node.column, astPath: node.astPath, message: `${what} not imported; write it in report.json` }));
  const sentence = (unit, cut = false) => {
    const end = cut && unit.text.includes('→') ? unit.text.indexOf('→') : unit.text.length;
    const text = unit.text.slice(0, end);
    let out = '';
    let last = 0;
    for (const match of text.matchAll(NUMBER)) {
      const id = `m-${metrics.length + 1}`;
      metrics.push({ id, raw: match[0].trim(), value: '', unit: '', period: '', subject: '', sourceRef: SOURCE_ID, locator: `L${unit.pos(match.index).line}`, certainty: 'unverified' });
      out += text.slice(last, match.index).replace(/[{}]/g, '$&$&') + `{m:${id}}`;
      last = match.index + match[0].length;
    }
    out += text.slice(last).replace(/[{}]/g, '$&$&');
    return out.replace(PLACEHOLDER, '').replace(/\s+/g, ' ').trim();
  };

  const report = {
    document: { name: basename(sourcePath), meta: [], lang: 'ko', profile: 'default', output: { formats: [doc.kind === 'html' ? 'html' : 'md'], target: 'file', theme: 'light' } },
    sources: [{ id: SOURCE_ID, title: basename(sourcePath), file: resolve(sourcePath), sha256: createHash('sha256').update(doc.source).digest('hex') }],
    entities: [],
    metrics,
    calculations: [],
    findings: [],
    actions: [],
    sections: [],
    summaryRefs: [],
    recommendationRefs: [],
    tables: [],
    charts: [],
    quotes: [],
    directives: [],
  };
  let section = null;
  let subsection = null;
  let titled = false;
  const home = (node) => {
    if (subsection) return subsection;
    if (!section) {
      section = { id: `sec-${report.sections.length + 1}`, title: '개요', subsections: [] };
      report.sections.push(section);
    }
    subsection = { id: `sub-${report.sections.length}-${section.subsections.length + 1}`, title: section.title, findingRefs: [], tableRefs: [], chartRefs: [] };
    section.subsections.push(subsection);
    diagnostics.push(diagnostic('INPUT', sourcePath, { line: node.line, column: node.column, astPath: node.astPath, message: `content without an H3 placed in subsection "${subsection.title}"; rename or split it in report.json` }));
    return subsection;
  };
  const addFinding = (claim, conditions, items, node) => {
    const finding = { id: `f-${report.findings.length + 1}`, kind: 'status', claim, conditions, certainty: 'unverified', evidenceRefs: [], actionRefs: [] };
    if (items.length) finding.items = items;
    finding.evidenceRefs = [...claim.matchAll(/\{m:([^}]+)\}/g)].map((m) => m[1]);
    report.findings.push(finding);
    home(node).findingRefs.push(finding.id);
  };
  const addAction = (fields, node) => {
    home(node);
    const action = { id: `a-${report.actions.length + 1}`, title: subsection.title, kind: 'direct', conditions: [], findingRefs: [...subsection.findingRefs], entityRefs: [] };
    for (const { label, units, sub } of fields) {
      const spec = ACTION_FIELDS[label];
      const texts = [...units, ...sub.flatMap((s) => s.units)].map((u) => sentence(u)).filter(Boolean);
      if (!spec || !texts.length) {
        skip(node, `action field ${label}`);
        continue;
      }
      if (spec.field === 'conditions') action.conditions.push(...texts);
      else if (spec.field === 'effect') action.effect = { kind: label === '예상 절감' ? 'money' : 'qualitative', sentence: texts.join(' ') };
      else action[spec.field] = texts.join(' ');
    }
    report.actions.push(action);
    subsection.actionRef = action.id;
    for (const finding of report.findings.filter((f) => subsection.findingRefs.includes(f.id))) finding.actionRefs.push(action.id);
  };

  for (const block of doc.blocks) {
    if (block.type === 'heading') {
      const title = stripNumbering(block.unit?.text ?? '');
      if (block.depth === 1 && !titled) {
        report.document.name = title || report.document.name;
        titled = true;
      } else if (block.depth === 2) {
        section = { id: `sec-${report.sections.length + 1}`, title, subsections: [] };
        subsection = null;
        report.sections.push(section);
      } else if (block.depth === 3 && section) {
        subsection = { id: `sub-${report.sections.length}-${section.subsections.length + 1}`, title, findingRefs: [], tableRefs: [], chartRefs: [] };
        section.subsections.push(subsection);
      } else if (!(block.depth === 3 && (block.zone === 'summary' || block.zone === 'recommend'))) skip(block, `heading "${title}"`);
    } else if (block.type === 'paragraph' && block.meta) {
      for (const unit of block.units) {
        for (const part of unit.text.split(/\s[·|]\s/)) {
          const [label, ...rest] = part.split(':');
          if (rest.length) report.document.meta.push({ label: label.trim(), value: rest.join(':').trim() });
          else skip(unit, `meta "${part.trim()}"`);
        }
      }
    } else if (block.type === 'list' && (block.zone === 'summary' || block.zone === 'recommend')) {
      for (const item of block.items) skip(item, block.zone === 'summary' ? 'summary item (use summaryRefs)' : 'recommendation item (use recommendationRefs)');
    } else if (block.type === 'list' && block.zone !== 'sources') {
      const fieldItems = block.items.filter((item) => item.field);
      for (const item of block.items.filter((i) => !i.field)) {
        const [first, ...extra] = item.units;
        const claim = first ? sentence(first, true) : '';
        if (!claim) {
          skip(item, 'empty finding');
          continue;
        }
        const items = item.sub.flatMap((nested) => {
          for (const deeper of nested.sub) skip(deeper, 'list item nested below a finding item');
          return nested.units.map((u) => sentence(u)).filter(Boolean);
        });
        addFinding(claim, extra.map((u) => sentence(u)).filter(Boolean), items, item);
      }
      if (fieldItems.length) addAction(fieldItems.map((item) => ({ label: item.field, units: item.units, sub: item.sub })), fieldItems[0]);
    } else if (block.type === 'paragraph' && (block.zone === 'body' || block.zone === 'title')) {
      for (const unit of block.units) {
        for (const { start, end } of splitSentences(unit.text)) {
          const claim = sentence({ text: unit.text.slice(start, end), pos: (k) => unit.pos(start + k) });
          if (claim) addFinding(claim, [], [], block);
        }
      }
    } else if (block.type === 'dl') {
      addAction(block.fields, block);
    } else if (block.type === 'table' && block.zone !== 'sources') {
      home(block);
      const [header, ...rows] = block.rows;
      const table = {
        id: `t-${report.tables.length + 1}`,
        title: subsection.title,
        columns: header.map((cell, i) => ({ id: `col-${i + 1}`, label: cell.text || `열 ${i + 1}`, kind: rows.every((r) => !r[i]?.text || /^[-+]?\p{Nd}/u.test(r[i].text)) ? 'metric' : 'label' })),
        rows: rows.map((row, r) => ({
          id: `row-${r + 1}`,
          cells: row.map((cell) => sentence({ text: cell.text, pos: () => ({ line: cell.line }) })),
        })),
      };
      report.tables.push(table);
      subsection.tableRefs.push(table.id);
    } else {
      skip(block, block.type === 'paragraph' ? 'paragraph' : `${block.type} block`);
    }
  }
  if (!titled) diagnostics.push(diagnostic('INPUT', sourcePath, { line: 1, column: 1, message: 'no H1 title; document.name set from the file name' }));
  return { report, diagnostics };
}
