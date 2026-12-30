import { fromMarkdown } from 'mdast-util-from-markdown';
import { gfmTableFromMarkdown } from 'mdast-util-gfm-table';
import { gfmTable } from 'micromark-extension-gfm-table';
import { parseFragment } from 'parse5';
import { normalizeDisplay } from '../text.mjs';
import { PLACEHOLDER, PLAIN_LABEL, makeUnit, pushHeading, units } from './model.mjs';
import { scanHtml } from './styles.mjs';

function mdText(node) {
  return node.value ?? (node.children ?? []).map(mdText).join('');
}

function mdHtml(m, node, astPath) {
  const fragment = parseFragment(node.value, { sourceCodeLocationInfo: true });
  scanHtml(m, fragment, node.position.start.offset, astPath, []);
  for (const element of m.elements.filter((e) => e.astPath.startsWith(astPath) && e.attrs.id !== undefined)) {
    m.pendingIds.push({ id: element.attrs.id, line: element.line, column: element.column });
  }
}

function appendText(m, start, end, lines) {
  const raw = m.source.slice(start, end);
  let at = 0;
  for (const quoted of raw.matchAll(/“[^”\n]*”/gu)) {
    if (quoted.index > at) lines.at(-1).push({ raw: raw.slice(at, quoted.index), start: start + at });
    lines.at(-1).push({ raw: PLACEHOLDER, start: start + quoted.index, fixed: true, identity: quoted[0] });
    at = quoted.index + quoted[0].length;
  }
  if (at < raw.length) lines.at(-1).push({ raw: raw.slice(at), start: start + at });
}

function mdInline(m, nodes, astPath, lines, context) {
  for (const [i, node] of nodes.entries()) {
    const path = `${astPath}/${i}`;
    const start = node.position.start.offset;
    switch (node.type) {
      case 'text': {
        appendText(m, start, node.position.end.offset, lines);
        break;
      }
      case 'break':
        lines.push([]);
        break;
      case 'strong':
        m.strongs.push({ text: normalizeDisplay(mdText(node)).text.trim(), context, ...m.position(start), astPath: path });
        mdInline(m, node.children, path, lines, context);
        break;
      case 'emphasis':
      case 'delete':
        mdInline(m, node.children, path, lines, context);
        break;
      case 'link':
        m.links.push({ href: node.url, text: normalizeDisplay(mdText(node)).text.trim(), ...m.position(start), astPath: path });
        lines.at(-1).push({ raw: PLACEHOLDER, start, fixed: true, identity: m.source.slice(start, node.position.end.offset) });
        break;
      case 'html':
        mdHtml(m, node, path);
        break;
      default:
        lines.at(-1).push({ raw: PLACEHOLDER, start, fixed: true, identity: m.source.slice(start, node.position.end.offset) });
    }
  }
}

function mdItem(m, item, astPath) {
  const at = m.position(item.position.start.offset);
  const lines = [[]];
  const sub = [];
  const linkStart = m.links.length;
  let field = null;
  for (const [i, child] of item.children.entries()) {
    const path = `${astPath}/children/${i}`;
    if (child.type === 'list') {
      child.children.forEach((nested, j) => sub.push(mdItem(m, nested, `${path}/children/${j}`)));
      continue;
    }
    if (child.type !== 'paragraph') continue;
    const [label, next] = child.children;
    const bold = i === 0 && label?.type === 'strong' && next?.type === 'text' && /^\s*:/.test(next.value);
    const plain = i === 0 && label?.type === 'text' ? PLAIN_LABEL.exec(label.value) : null;
    if (bold || plain) {
      const body = bold ? next : label;
      field = plain ? plain[1] : normalizeDisplay(mdText(label)).text.trim();
      if (bold) m.strongs.push({ text: field, context: 'label', ...m.position(label.position.start.offset), astPath: `${path}/0` });
      const start = body.position.start.offset;
      const raw = m.source.slice(start, body.position.end.offset);
      const cut = raw.indexOf(':') + 1;
      appendText(m, start + cut, body.position.end.offset, lines);
      mdInline(m, child.children.slice(bold ? 2 : 1), path, lines, 'body');
    } else {
      if (lines.at(-1).length) lines.push([]);
      mdInline(m, child.children, path, lines, 'body');
    }
  }
  return { field, units: units(m, lines, astPath), sub, links: m.links.slice(linkStart), ...at, astPath };
}

export function parseMarkdown(m) {
  // A line break in a quotation is an inline element in the rendered
  // Markdown. Keep each quote in one text node without shifting offsets.
  const source = m.source.replace(/“[^”\n]*”/gu, quote => quote.replaceAll('<br>', '    '));
  const tree = fromMarkdown(source, { extensions: [gfmTable()], mdastExtensions: [gfmTableFromMarkdown()] });
  tree.children.forEach((node, i) => {
    const astPath = `/children/${i}`;
    const at = { ...m.position(node.position.start.offset), astPath };
    const inline = (children, context) => {
      const lines = [[]];
      mdInline(m, children, astPath, lines, context);
      return lines;
    };
    switch (node.type) {
      case 'heading':
        pushHeading(m, { type: 'heading', depth: node.depth, unit: makeUnit(m, inline(node.children, 'heading').flat(), astPath), ...at });
        break;
      case 'paragraph': {
        const linkStart = m.links.length;
        const found = units(m, inline(node.children, 'body'), astPath);
        if (found.length) m.blocks.push({ type: 'paragraph', units: found, links: m.links.slice(linkStart), ...at });
        break;
      }
      case 'list':
        m.blocks.push({ type: 'list', ordered: Boolean(node.ordered), items: node.children.map((item, j) => mdItem(m, item, `${astPath}/children/${j}`)), ...at });
        break;
      case 'table':
        m.blocks.push({
          type: 'table',
          rows: node.children.map((row, r) =>
            row.children.map((cell, c) => {
              const path = `${astPath}/children/${r}/children/${c}`;
              const lines = [[]];
              mdInline(m, cell.children, path, lines, r === 0 ? 'header' : 'cell');
              const unit = makeUnit(m, lines.flat(), path);
              return { text: unit ? unit.text.trim() : '', ...m.position(cell.position.start.offset), astPath: path };
            }),
          ),
          ...at,
        });
        break;
      case 'html':
        mdHtml(m, node, astPath);
        break;
      case 'thematicBreak':
      case 'definition':
        break;
      default:
        m.blocks.push({ type: node.type === 'blockquote' ? 'quote' : node.type, ...at });
    }
  });
}
