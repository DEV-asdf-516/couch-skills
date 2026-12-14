import { sentenceFields } from './report.mjs';
import { splitSentences } from './text.mjs';

const TOKEN = /\{\s*([mcelqMCELQ])\s*:\s*([A-Za-z0-9_.-]+)\s*\}/g;
const ITEM = '(?:\\{[mcelq]:[A-Za-z0-9_.-]+\\}|[\\p{L}\\p{N}]{1,6})';
const DOT_LIST = new RegExp(`(?<![\\p{L}\\p{N}])${ITEM}(?:\\s*\\u00B7\\s*${ITEM})+(?![\\p{L}\\p{N}])`, 'gu');
const ANCHOR = /\s*\{#[A-Za-z0-9_-]+\}$/;

function nodePointers(report) {
  const pointers = new Map();
  for (const [key, list] of Object.entries(report)) {
    if (!Array.isArray(list)) continue;
    list.forEach((item, i) => {
      if (typeof item?.id === 'string') pointers.set(item.id, `/${key}/${i}`);
    });
  }
  report.sections.forEach((s, i) => s.subsections.forEach((sub, j) => pointers.set(sub.id, `/sections/${i}/subsections/${j}`)));
  return pointers;
}

const getAt = (root, pointer) => pointer.split('/').slice(1).reduce((node, key) => node[key], root);
export function setAt(root, pointer, value) {
  const keys = pointer.split('/').slice(1);
  const last = keys.pop();
  keys.reduce((node, key) => node[key], root)[last] = value;
}

function cleanSentence(text) {
  const kinds = [];
  let next = text.replace(/\s+/gu, ' ').trim();
  if (next !== text) kinds.push('whitespace');
  const tokens = next.replace(TOKEN, (_, kind, id) => `{${kind.toLowerCase()}:${id}}`);
  if (tokens !== next) kinds.push('token');
  next = tokens;
  const dots = next.replace(DOT_LIST, (run) => run.replace(/\s*·\s*/gu, ', '));
  if (dots !== next) kinds.push('middot');
  return { text: dots, kinds };
}

export function fixReport(input) {
  const report = structuredClone(input);
  const applied = [];
  const pointers = nodePointers(report);
  const preserved = report.directives
    .filter((d) => d.kind === 'preserve')
    .flatMap((d) => d.refs.map((ref) => pointers.get(ref)))
    .filter(Boolean);
  const isPreserved = (pointer) => preserved.some((p) => pointer === p || pointer.startsWith(`${p}/`));
  const record = (pointer, before, after, kinds, basis = before) => {
    if (isPreserved(pointer) || JSON.stringify(before) === JSON.stringify(after)) return;
    setAt(report, pointer, after);
    applied.push({ pointer, before, after, kinds, basis });
  };

  const arrays = new Set();
  for (const { pointer } of sentenceFields(report)) {
    const parent = pointer.slice(0, pointer.lastIndexOf('/'));
    if (/\/(conditions|items)$/.test(parent)) arrays.add(parent);
    else if (!/\/cells$/.test(parent)) {
      const before = getAt(report, pointer);
      const { text, kinds } = cleanSentence(before);
      record(pointer, before, text, kinds);
    }
  }
  for (const pointer of arrays) {
    const before = getAt(report, pointer);
    const kinds = new Set();
    const after = before.flatMap((item) => {
      const { text, kinds: itemKinds } = cleanSentence(item);
      itemKinds.forEach((k) => kinds.add(k));
      const parts = splitSentences(text).map(({ start, end }) => text.slice(start, end));
      if (parts.length > 1) kinds.add('split');
      return parts;
    });
    record(pointer, before, after, [...kinds]);
  }

  report.sections.forEach((section, i) => {
    const fixTitle = (pointer, title, prefix) => {
      let next = title.replace(/\s+/gu, ' ').trim();
      const kinds = next === title ? [] : ['whitespace'];
      if (prefix.test(next)) {
        next = next.replace(prefix, '');
        kinds.push('numbering');
      }
      if (ANCHOR.test(next)) {
        next = next.replace(ANCHOR, '');
        kinds.push('anchor');
      }
      record(pointer, title, next, kinds, next);
    };
    fixTitle(`/sections/${i}/title`, section.title, new RegExp(`^${i + 1}\\.\\s+`));
    section.subsections.forEach((sub, j) =>
      fixTitle(`/sections/${i}/subsections/${j}/title`, sub.title, new RegExp(`^${i + 1}-${j + 1}\\.\\s+`)),
    );
  });
  return { report, applied };
}
