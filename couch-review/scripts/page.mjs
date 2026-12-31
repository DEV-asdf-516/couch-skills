import { createHash } from 'node:crypto';
import { readFileSync } from 'node:fs';
import { commentsScript } from '../../couch-comments/load.mjs';

// The published artifact contains one classic script. Dependencies and state come
// first, and the last file starts rendering after every handler is defined.
const scripts = [
  'state', 'index', 'viewport', 'diff', 'search', 'folds', 'navigation',
  'threads', 'references', 'controls', 'bookmarks', 'reads', 'start',
];
const read = (path) => readFileSync(new URL(path, import.meta.url), 'utf8');
const ui = (name) => read(`ui/${name}`).replace(/\r?\n$/, '');

export function pageShell() {
  const script = scripts.map((name) => ui(`${name}.js`)).join('\n\n');
  if (/<\/script|<!--/i.test(script)) throw new Error('review script contains an HTML boundary');
  return read('template.html')
    .replace('/*__STYLES__*/', () => ui('review.css'))
    .replace('/*__COMMENTS__*/', () => commentsScript())
    .replace('/*__REVIEW__*/', () => script);
}

export function pageHash() {
  return createHash('sha1').update(pageShell()).digest('hex');
}
