import { extname } from 'node:path';
import * as csstree from 'css-tree';
import { anchorTo, assignRoles, createModel } from './document/model.mjs';
import { collectCss } from './document/styles.mjs';
import { parseMarkdown } from './document/markdown.mjs';
import { parseHtml } from './document/html.mjs';

export { ACTION_FIELDS, stripNumbering } from './document/model.mjs';

const KINDS = { '.md': 'markdown', '.markdown': 'markdown', '.html': 'html', '.htm': 'html', '.css': 'css' };

export const documentKind = (path) => KINDS[extname(path).toLowerCase()];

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
