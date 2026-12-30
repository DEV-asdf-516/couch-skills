import { parse } from 'parse5';
import { normalizeDisplay } from '../text.mjs';
import { PLACEHOLDER, anchorTo, makeUnit, pushHeading, units } from './model.mjs';
import { scanHtml } from './styles.mjs';

const INLINE = new Set(['a', 'abbr', 'b', 'bdi', 'bdo', 'br', 'cite', 'code', 'data', 'del', 'dfn', 'em', 'i', 'img', 'ins', 'kbd', 'mark', 'q', 's', 'samp', 'small', 'span', 'strong', 'sub', 'sup', 'time', 'u', 'var', 'wbr']);
const OPAQUE_INLINE = new Set(['code', 'kbd', 'samp', 'img', 'var', 'q']);
const NOT_RENDERED = new Set(['script', 'style', 'template', 'noscript', 'iframe', 'object', 'embed', 'link', 'meta', 'title', 'head', 'base']);

function htmlInline(m, nodes, lines, context, astPath) {
  for (const [i, node] of nodes.entries()) {
    const loc = node.sourceCodeLocation;
    const path = `${astPath}/${node.nodeName}[${i}]`;
    if (node.nodeName === '#text') {
      const slice = m.source.slice(loc.startOffset, loc.endOffset);
      const exact = normalizeDisplay(slice).text === normalizeDisplay(node.value).text;
      lines.at(-1).push({ raw: exact ? slice : node.value, start: loc.startOffset });
      continue;
    }
    if (!node.tagName || NOT_RENDERED.has(node.tagName)) continue;
    const at = m.position(loc.startOffset);
    if (node.tagName === 'br') lines.push([]);
    else if (node.tagName === 'a') {
      const href = node.attrs.find((a) => a.name === 'href')?.value;
      const linkLines = [[]];
      htmlInline(m, node.childNodes, linkLines, context, path);
      const unit = makeUnit(m, linkLines.flat(), path);
      if (href !== undefined) m.links.push({ href, text: unit ? unit.text.trim() : '', ...at, astPath: path });
      lines.at(-1).push({ raw: PLACEHOLDER, start: loc.startOffset, fixed: true, identity: m.source.slice(loc.startOffset, loc.endOffset) });
    } else if (OPAQUE_INLINE.has(node.tagName) || node.tagName === 'svg') {
      lines.at(-1).push({ raw: PLACEHOLDER, start: loc.startOffset, fixed: true, identity: m.source.slice(loc.startOffset, loc.endOffset) });
    } else {
      if (node.tagName === 'strong' || node.tagName === 'b') {
        const inner = [[]];
        htmlInline(m, node.childNodes, inner, context, path);
        const unit = makeUnit(m, inner.flat(), path);
        const next = nodes[i + 1];
        const label = node.tagName === 'b' && i === 0 && next?.nodeName === '#text' && next.value.startsWith(':');
        m.strongs.push({ text: unit ? unit.text.trim() : '', context: label ? 'label' : context, ...at, astPath: path });
      }
      htmlInline(m, node.childNodes, lines, context, path);
    }
  }
}

const isInline = (node) => node.nodeName === '#text' || INLINE.has(node.tagName);

const JUMP = new RegExp(`^(?:조치|상세)\\s*${PLACEHOLDER}$`, 'u');

function htmlItem(m, li, astPath) {
  const inline = li.childNodes.filter((n) => isInline(n) || (n.tagName && !['ul', 'ol'].includes(n.tagName) && !NOT_RENDERED.has(n.tagName)));
  const lines = [[]];
  const linkStart = m.links.length;
  htmlInline(m, inline, lines, 'body', astPath);
  const sub = li.childNodes
    .filter((n) => n.tagName === 'ul' || n.tagName === 'ol')
    .flatMap((list, k) => list.childNodes.filter((n) => n.tagName === 'li').map((n, j) => htmlItem(m, n, `${astPath}/list[${k}]/li[${j}]`)));
  const all = units(m, lines, astPath);
  const text = all.filter((u) => !JUMP.test(u.text.trim()));
  return { field: null, units: text, jump: text.length < all.length || sub.some((s) => s.jump), sub, links: m.links.slice(linkStart), ...m.position(li.sourceCodeLocation.startOffset), astPath };
}

function htmlBlocks(m, parent, astPath) {
  let run = [];
  const flush = () => {
    if (!run.length) return;
    const lines = [[]];
    const linkStart = m.links.length;
    const path = `${astPath}/#inline`;
    htmlInline(m, run, lines, 'body', path);
    const found = units(m, lines, path);
    if (found.length) m.blocks.push({ type: 'paragraph', units: found, links: m.links.slice(linkStart), line: found[0].line, column: found[0].column, astPath: path });
    run = [];
  };
  for (const [i, node] of parent.childNodes.entries()) {
    if (isInline(node)) {
      const inlineId = node.attrs?.find((a) => a.name === 'id')?.value;
      if (inlineId !== undefined && !node.childNodes.length) m.pendingIds.push({ id: inlineId, ...m.position(node.sourceCodeLocation.startOffset) });
      run.push(node);
      continue;
    }
    flush();
    if (!node.tagName || NOT_RENDERED.has(node.tagName)) continue;
    const path = `${astPath}/${node.tagName}[${i}]`;
    const at = { ...m.position(node.sourceCodeLocation.startOffset), astPath: path };
    const id = node.attrs.find((a) => a.name === 'id')?.value;
    const children = node.childNodes;
    if (/^h[1-6]$/.test(node.tagName)) {
      const lines = [[]];
      htmlInline(m, children, lines, 'heading', path);
      if (id !== undefined) m.pendingIds.push({ id, ...at });
      pushHeading(m, { type: 'heading', depth: Number(node.tagName[1]), unit: makeUnit(m, lines.flat(), path), ...at });
      continue;
    }
    if (id !== undefined) {
      const hasText = Boolean(node.childNodes.length);
      if (hasText) anchorTo(m, id, null, at);
      else m.pendingIds.push({ id, ...at });
    }
    if (node.tagName === 'p') {
      const lines = [[]];
      const linkStart = m.links.length;
      htmlInline(m, children, lines, 'body', path);
      m.blocks.push({ type: 'paragraph', units: units(m, lines, path), links: m.links.slice(linkStart), ...at });
    } else if (node.tagName === 'ul' || node.tagName === 'ol') {
      const items = children.filter((n) => n.tagName === 'li').map((li, j) => htmlItem(m, li, `${path}/li[${j}]`));
      m.blocks.push({ type: 'list', ordered: node.tagName === 'ol', items, ...at });
    } else if (node.tagName === 'table') {
      const rows = [];
      const walkRows = (el) => {
        for (const child of el.childNodes ?? []) {
          if (child.tagName === 'tr') {
            rows.push(
              child.childNodes.filter((c) => c.tagName === 'td' || c.tagName === 'th').map((cell, c) => {
                const lines = [[]];
                const cellPath = `${path}/tr[${rows.length}]/${cell.tagName}[${c}]`;
                htmlInline(m, cell.childNodes, lines, cell.tagName === 'th' ? 'header' : 'cell', cellPath);
                const unit = makeUnit(m, lines.flat(), cellPath);
                return { text: unit ? unit.text.trim() : '', header: cell.tagName === 'th', ...m.position(cell.sourceCodeLocation.startOffset), astPath: cellPath };
              }),
            );
          } else if (child.tagName) walkRows(child);
        }
      };
      walkRows(node);
      m.blocks.push({ type: 'table', rows, ...at });
    } else if (node.tagName === 'dl') {
      const fields = [];
      for (const [j, child] of children.entries()) {
        const childPath = `${path}/${child.tagName}[${j}]`;
        if (child.tagName === 'dt') {
          const lines = [[]];
          htmlInline(m, child.childNodes, lines, 'label', childPath);
          const unit = makeUnit(m, lines.flat(), childPath);
          fields.push({ label: unit ? unit.text.trim() : '', units: [], sub: [], ...m.position(child.sourceCodeLocation.startOffset), astPath: childPath });
        } else if (child.tagName === 'dd' && fields.length) {
          const item = htmlItem(m, child, childPath);
          fields.at(-1).units.push(...item.units);
          fields.at(-1).sub.push(...item.sub);
        }
      }
      m.blocks.push({ type: 'dl', fields, ...at });
    } else if (node.tagName === 'blockquote') {
      m.blocks.push({ type: 'quote', ...at });
    } else if (node.tagName === 'pre') {
      m.blocks.push({ type: 'code', ...at });
    } else if (node.tagName === 'svg' || node.tagName === 'figure') {
      m.blocks.push({ type: 'figure', ...at });
    } else {
      htmlBlocks(m, node, path);
    }
  }
  flush();
}

export function parseHtml(m) {
  const tree = parse(m.source, { sourceCodeLocationInfo: true });
  scanHtml(m, tree, 0, '', []);
  const html = tree.childNodes.find((n) => n.tagName === 'html');
  const body = html?.childNodes.find((n) => n.tagName === 'body');
  if (body) htmlBlocks(m, body, '/html/body');
  for (const pending of m.pendingIds.splice(0)) anchorTo(m, pending.id, null, pending);
  for (const element of m.elements) {
    if (element.attrs.id !== undefined && !m.anchors.has(element.attrs.id)) m.anchors.set(element.attrs.id, { block: null, line: element.line, column: element.column });
  }
  m.duplicateIds = [];
  const ids = new Map();
  for (const element of m.elements) {
    if (element.attrs.id === undefined) continue;
    if (ids.has(element.attrs.id)) m.duplicateIds.push({ id: element.attrs.id, line: element.line, column: element.column, astPath: element.astPath });
    else ids.set(element.attrs.id, element);
  }
}
