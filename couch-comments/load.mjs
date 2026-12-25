import { readFileSync } from 'node:fs';

const read = (name) => readFileSync(new URL(name, import.meta.url), 'utf8');

const parts = { REPLIES: 'replies.js', EDITOR: 'editor.js', COMPOSER: 'composer.js' };
export const commentFiles = ['load.mjs', 'comments.css', 'comments.js', ...Object.values(parts)];

export function commentsScript() {
  const css = JSON.stringify(read('comments.css')).replace(/</g, '\\u003c');
  const script = read('comments.js')
    .replace(/^ +\/\*__(\w+)__\*\//gm, (_, key) => read(parts[key]).replace(/\r?\n$/, ''))
    .replace('__COUCH_COMMENTS_CSS__', () => css);
  if (/<\/script|<!--/i.test(script)) throw new Error('comments.js must not contain a closing script tag or an HTML comment');
  return script;
}
