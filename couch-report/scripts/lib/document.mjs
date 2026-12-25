import { extname } from 'node:path';
import * as csstree from 'css-tree';
import { fromMarkdown } from 'mdast-util-from-markdown';
import { gfmTableFromMarkdown } from 'mdast-util-gfm-table';
import { gfmTable } from 'micromark-extension-gfm-table';
import { parse, parseFragment } from 'parse5';
import { reportCommentsScript } from './comments.mjs';
import { normalizeDisplay } from './text.mjs';

const KINDS = { '.md': 'markdown', '.markdown': 'markdown', '.html': 'html', '.htm': 'html', '.css': 'css' };
const PLACEHOLDER = '\uFFFC';
export const ACTION_FIELDS = {
  조치: { role: 'action', field: 'do' },
  '예상 효과': { role: 'effect', field: 'effect' },
  '예상 절감': { role: 'effect', field: 'effect' },
  '산정 조건': { role: 'condition', field: 'conditions' },
  현황: { role: 'status', field: 'status' },
};
const PLAIN_LABEL = new RegExp(`^(${Object.keys(ACTION_FIELDS).join('|')}):`);
const INLINE = new Set(['a', 'abbr', 'b', 'bdi', 'bdo', 'br', 'cite', 'code', 'data', 'del', 'dfn', 'em', 'i', 'img', 'ins', 'kbd', 'mark', 'q', 's', 'samp', 'small', 'span', 'strong', 'sub', 'sup', 'time', 'u', 'var', 'wbr']);
const OPAQUE_INLINE = new Set(['code', 'kbd', 'samp', 'img', 'var', 'q']);
const NOT_RENDERED = new Set(['script', 'style', 'template', 'noscript', 'iframe', 'object', 'embed', 'link', 'meta', 'title', 'head', 'base']);

export const documentKind = (path) => KINDS[extname(path).toLowerCase()];
export const stripNumbering = (title) => title.replace(/^\s*\d+(?:-\d+)?\.\s*/, '').trim();

function createModel(kind, file, source) {
  const lineStarts = [0];
  for (let i = 0; i < source.length; i++) if (source[i] === '\n') lineStarts.push(i + 1);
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
  return {
    kind,
    file,
    source,
    position,
    blocks: [],
    links: [],
    strongs: [],
    anchors: new Map(),
    duplicateIds: [],
    outOfScope: [],
    rules: [],
    elements: [],
    svgs: [],
    sentences: [],
    pendingIds: [],
  };
}

function makeUnit(m, pieces, astPath) {
  let raw = '';
  const bases = [];
  for (const piece of pieces) {
    bases.push({ at: raw.length, start: piece.start, fixed: piece.fixed });
    raw += piece.raw;
  }
  const { text, toSource } = normalizeDisplay(raw);
  if (!text.replaceAll(PLACEHOLDER, '').trim()) return null;
  const offset = (index) => {
    const r = toSource(index);
    let base = bases[0];
    for (const b of bases) if (b.at <= r) base = b;
    return base.fixed ? base.start : base.start + (r - base.at);
  };
  const pos = (index) => m.position(offset(index));
  return { text, astPath, pos, ...pos(Math.max(0, text.search(/\S/))) };
}

const units = (m, lines, astPath) => lines.map((pieces) => makeUnit(m, pieces, astPath)).filter(Boolean);

function anchorTo(m, id, block, at) {
  if (m.anchors.has(id)) m.duplicateIds.push({ id, ...at });
  else m.anchors.set(id, { block, ...at });
}

function pushHeading(m, block) {
  m.blocks.push(block);
  for (const pending of m.pendingIds.splice(0)) anchorTo(m, pending.id, block, pending);
  if (block.unit) {
    const slug = block.unit.text.trim().toLowerCase().replace(/[^\p{L}\p{N}\s-]/gu, '').replace(/\s+/g, '-');
    if (!m.anchors.has(slug)) m.anchors.set(slug, { block, line: block.line, column: block.column, slug: true });
  }
}

const isReportComments = (script) => script.attrs.length === 0 && script.childNodes.map((t) => t.value ?? '').join('') === reportCommentsScript();

function scanHtml(m, node, base, astPath, ancestors) {
  for (const [i, child] of (node.childNodes ?? []).entries()) {
    if (!child.tagName) continue;
    const loc = child.sourceCodeLocation;
    const at = m.position(base + (loc?.startOffset ?? 0));
    const path = `${astPath}/${child.tagName}[${i}]`;
    const attrs = Object.fromEntries(child.attrs.map((a) => [a.name.toLowerCase(), a.value]));
    const element = { tag: child.tagName, attrs, ancestors, node: child, astPath: path, ...at };
    m.elements.push(element);
    const out = (what) => m.outOfScope.push({ what, ...at, astPath: path });
    if (child.tagName === 'script' && !isReportComments(child)) out(`script${attrs.src ? ` ${attrs.src}` : ''}`);
    if (['iframe', 'object', 'embed'].includes(child.tagName)) out(child.tagName);
    if (child.tagName === 'link' && /\bstylesheet\b/i.test(attrs.rel ?? '')) out(`external stylesheet ${attrs.href ?? ''}`.trim());
    for (const name of Object.keys(attrs)) {
      if (name.startsWith('on')) out(`event attribute ${name}`);
      if (['href', 'src', 'action'].includes(name) && /^\s*javascript:/i.test(attrs[name])) out(`javascript URL in ${name}`);
    }
    if (child.tagName === 'style') {
      const text = child.childNodes.map((t) => t.value ?? '').join('');
      const start = child.childNodes[0]?.sourceCodeLocation?.startOffset ?? loc?.startOffset ?? 0;
      const where = m.position(base + start);
      collectCss(m, csstree.parse(text, { positions: true, line: where.line, column: where.column }), null, null, path);
    }
    if (attrs.style !== undefined) {
      const ast = csstree.parse(attrs.style, { context: 'declarationList', positions: true });
      m.rules.push({ selector: null, element, media: null, decls: declarations(ast, at, path), ...at, astPath: `${path}/@style` });
    }
    if (child.tagName === 'svg') m.svgs.push(element);
    scanHtml(m, child.tagName === 'template' ? child.content : child, base, path, [...ancestors, element]);
  }
}

function declarations(block, at, astPath) {
  return block.children.toArray().filter((d) => d.type === 'Declaration').map((d) => ({
    property: d.property.toLowerCase(),
    value: csstree.generate(d.value).trim(),
    important: Boolean(d.important),
    ...(d.loc ? { line: d.loc.start.line, column: d.loc.start.column } : at),
    astPath,
  }));
}

function collectCss(m, ast, media, element, astPath) {
  for (const [i, node] of ast.children.toArray().entries()) {
    const at = { line: node.loc.start.line, column: node.loc.start.column };
    const path = `${astPath}/css[${i}]`;
    if (node.type === 'Rule') {
      m.rules.push({ selector: csstree.generate(node.prelude), media, element, decls: declarations(node.block, at, path), ...at, astPath: path });
    } else if (node.type === 'Atrule') {
      const prelude = node.prelude ? csstree.generate(node.prelude) : '';
      if (node.name === 'import') m.outOfScope.push({ what: `external stylesheet @import ${prelude}`, ...at, astPath: path });
      else if (node.name === 'media' && node.block) collectCss(m, node.block, prelude, element, path);
      else if (node.block) {
        const decls = node.block.children.toArray().some((d) => d.type === 'Declaration') ? declarations(node.block, at, path) : [];
        m.rules.push({ selector: `@${node.name} ${prelude}`.trim(), media, element, decls, ...at, astPath: path });
      }
    }
  }
}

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

function mdInline(m, nodes, astPath, lines, context) {
  for (const [i, node] of nodes.entries()) {
    const path = `${astPath}/${i}`;
    const start = node.position.start.offset;
    switch (node.type) {
      case 'text': {
        const raw = m.source.slice(start, node.position.end.offset);
        let at = 0;
        for (const quoted of raw.matchAll(/“[^”\n]*”/gu)) {
          if (quoted.index > at) lines.at(-1).push({ raw: raw.slice(at, quoted.index), start: start + at });
          lines.at(-1).push({ raw: PLACEHOLDER, start: start + quoted.index, fixed: true });
          at = quoted.index + quoted[0].length;
        }
        if (at < raw.length) lines.at(-1).push({ raw: raw.slice(at), start: start + at });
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
        lines.at(-1).push({ raw: PLACEHOLDER, start, fixed: true });
        break;
      case 'html':
        mdHtml(m, node, path);
        break;
      default:
        lines.at(-1).push({ raw: PLACEHOLDER, start, fixed: true });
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
      lines.at(-1).push({ raw: raw.slice(cut), start: start + cut });
      mdInline(m, child.children.slice(bold ? 2 : 1), path, lines, 'body');
    } else {
      if (lines.at(-1).length) lines.push([]);
      mdInline(m, child.children, path, lines, 'body');
    }
  }
  return { field, units: units(m, lines, astPath), sub, links: m.links.slice(linkStart), ...at, astPath };
}

function parseMarkdown(m) {
  const tree = fromMarkdown(m.source, { extensions: [gfmTable()], mdastExtensions: [gfmTableFromMarkdown()] });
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
      lines.at(-1).push({ raw: PLACEHOLDER, start: loc.startOffset, fixed: true });
    } else if (OPAQUE_INLINE.has(node.tagName) || node.tagName === 'svg') {
      lines.at(-1).push({ raw: PLACEHOLDER, start: loc.startOffset, fixed: true });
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

function parseHtml(m) {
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

function assignRoles(m) {
  let zone = 'front';
  let previous = null;
  const add = (unit, role, field) =>
    m.sentences.push({
      text: role === 'claim' && field === 'claim' && unit.text.includes('→') ? unit.text.slice(0, unit.text.indexOf('→')) : unit.text,
      role,
      field,
      raw: unit.text,
      nodes: [],
      action: undefined,
      line: unit.line,
      column: unit.column,
      astPath: unit.astPath,
      pos: unit.pos,
    });
  for (const block of m.blocks) {
    block.zone = zone;
    if (block.type === 'heading') {
      const title = stripNumbering(block.unit?.text ?? '');
      if (block.depth === 1) zone = 'title';
      else if (block.depth === 2) zone = /^(출처|참고|근거)/.test(title) ? 'sources' : 'body';
      else if (block.depth === 3 && zone !== 'body' && zone !== 'sources') zone = title === '요약' ? 'summary' : title === '권장 조치안' ? 'recommend' : zone;
      block.zone = zone;
    } else if (block.type === 'paragraph') {
      block.meta = previous?.type === 'heading' && previous.depth === 1;
      if (!block.meta && zone !== 'sources') for (const unit of block.units) add(unit, zone === 'summary' ? 'summary' : 'claim', 'text');
    } else if (block.type === 'list' && zone !== 'sources') {
      const visit = (item, inherited) => {
        const spec = item.field ? ACTION_FIELDS[item.field] : null;
        const role = inherited ?? (zone === 'summary' || zone === 'recommend' ? 'summary' : spec ? spec.role : 'claim');
        const field = inherited === 'item' ? 'items' : inherited ? 'conditions' : spec ? spec.field : 'claim';
        const finding = !inherited && !spec && role === 'claim';
        item.units.forEach((unit, i) => (finding && i > 0 ? add(unit, 'condition', 'conditions') : add(unit, role, field)));
        for (const child of item.sub) visit(child, spec ? spec.role : role === 'summary' ? 'summary' : finding || role === 'item' ? 'item' : 'claim');
      };
      for (const item of block.items) visit(item, null);
    } else if (block.type === 'dl') {
      for (const field of block.fields) {
        const spec = ACTION_FIELDS[field.label];
        const role = spec ? spec.role : 'claim';
        for (const unit of [...field.units, ...field.sub.flatMap((s) => s.units)]) add(unit, role, spec ? spec.field : 'text');
      }
    }
    previous = block;
  }
}

export function parseDocument(path, source) {
  const kind = documentKind(path);
  const m = createModel(kind, path, source);
  if (kind === 'markdown') parseMarkdown(m);
  else if (kind === 'html') parseHtml(m);
  else if (kind === 'css') collectCss(m, csstree.parse(source, { positions: true }), null, null, '');
  else throw new Error(`unsupported document type: ${path}`);
  for (const pending of m.pendingIds.splice(0)) anchorTo(m, pending.id, null, pending);
  assignRoles(m);
  return m;
}
