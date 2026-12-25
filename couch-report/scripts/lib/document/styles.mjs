import * as csstree from 'css-tree';
import { reportCommentsScript } from '../comments.mjs';

const isReportComments = (script) => script.attrs.length === 0 && script.childNodes.map((t) => t.value ?? '').join('') === reportCommentsScript();

export function scanHtml(m, node, base, astPath, ancestors) {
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

export function collectCss(m, ast, media, element, astPath) {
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
