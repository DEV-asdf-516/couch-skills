import { readFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { commentsScript } from '../../../couch-comments/load.mjs';

export { commentFiles } from '../../../couch-comments/load.mjs';

export const SHARED_COMMENTS = fileURLToPath(new URL('../../../couch-comments/', import.meta.url));
const asset = (name) => readFileSync(new URL(`../../assets/${name}`, import.meta.url), 'utf8');

export function reportCommentsScript() {
  const css = JSON.stringify(asset('comments.css')).replace(/</g, '\\u003c');
  return `\n${asset('copy.js')}${commentsScript()}${asset('comments.js').replace('__COUCH_REPORT_COMMENTS_CSS__', () => css)}`;
}
