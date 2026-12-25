// 참조: build.mjs 가 refs.mjs 로 모은 TypeScript 심볼. "파일번호:줄:이름" 으로 찾는다.
const REFS = DATA.refs;
const unpackRefs = (packed) => (packed ? packed.split('|').map((g) => {
  const [p, lines] = g.split(':');
  return [Number(p), lines.split(',').map(Number)];
}) : []);
const REF_AT = new Map();
REFS?.symbols.forEach(([name, defs, refs], i) => {
  for (const [p, lines] of [...unpackRefs(defs), ...unpackRefs(refs)]) for (const l of lines) REF_AT.set(`${p}:${l}:${name}`, i);
});
const REF_PATH = new Map(REFS?.paths.map((p, i) => [p, i]) ?? []);
const newLines = new Map();
function newLineText(f, line) {
  if (!newLines.has(f.id)) newLines.set(f.id, new Map(f.hunks.flatMap((h) => h.lines.filter(([t]) => t !== '-').map(([, , n, s]) => [n, s]))));
  return newLines.get(f.id).get(line) ?? '';
}
function wordAt(x, y) {
  let node = null;
  let offset = 0;
  if (document.caretPositionFromPoint) { const pos = document.caretPositionFromPoint(x, y); node = pos?.offsetNode; offset = pos?.offset ?? 0; }
  else if (document.caretRangeFromPoint) { const range = document.caretRangeFromPoint(x, y); node = range?.startContainer; offset = range?.startOffset ?? 0; }
  if (!node || node.nodeType !== Node.TEXT_NODE || !node.parentElement?.closest('.c')) return null;
  const text = node.textContent;
  const isWord = (ch) => /[\w$#]/.test(ch ?? '');
  let a = offset;
  let b = offset;
  while (a > 0 && isWord(text[a - 1])) a--;
  while (b < text.length && isWord(text[b])) b++;
  return a < b ? text.slice(a, b) : null;
}
function closeRefs() { $('#refs')?.remove(); }
function openRefs(f, line, name, row) {
  if (!REFS) return false;
  const p = REF_PATH.get(f.path);
  const i = REF_AT.get(`${p}:${line}:${name}`) ?? REF_AT.get(`${p}:${line}:${name.replace(/^#/, '')}`);
  if (i === undefined) return false;
  closeRefs();
  const [symbol, defs, refs] = REFS.symbols[i];
  // 지금 파일, 페이지에 있는 파일, 나머지 순.
  const rank = (gp) => (gp === p ? 0 : BY_PATH.has(REFS.paths[gp]) ? 1 : 2);
  const order = (groups) => groups.sort((x, y) => rank(x[0]) - rank(y[0]) || REFS.paths[x[0]].localeCompare(REFS.paths[y[0]]));
  const count = (groups) => groups.reduce((sum, [, lines]) => sum + lines.length, 0);
  const d = order(unpackRefs(defs));
  const r = order(unpackRefs(refs));
  const list = el('div', { class: 'refs-list' });
  for (const [title, groups] of [[`정의 ${count(d)}`, d], [`사용 ${count(r)}`, r]]) {
    if (!groups.length) continue;
    list.append(el('h3', { text: title }));
    for (const [gp, lines] of groups) {
      const path = REFS.paths[gp];
      const target = BY_PATH.get(path);
      list.append(el('div', { class: 'refs-file', text: target && !target.ctx ? path : `${path} (변경 없음)` }));
      for (const l of lines) {
        const text = (target ? newLineText(target, l) : REFS.snippets[gp]?.[l] ?? '').trim();
        const kids = [el('span', { class: 'n', text: l }), el('code', { text })];
        list.append(target
          ? el('a', { class: `refs-row${gp === p && l === line ? ' here' : ''}`, href: `#${target.id}-n${l}` }, ...kids)
          : el('div', { class: 'refs-row off' }, ...kids));
      }
    }
  }
  document.body.append(el('div', { class: 'refs', id: 'refs', role: 'dialog', 'aria-label': `${symbol} 참조` },
    el('div', { class: 'refs-head' },
      el('b', { text: symbol }),
      el('span', { class: 'meta', text: `정의 ${count(d)}, 사용 ${count(r)}` }),
      el('span', { style: 'flex:1' }),
      el('button', { class: 'btn', type: 'button', onclick: () => { closeRefs(); openComposer(f, 'n', line, row.dataset.code, row); } }, '코멘트'),
      el('button', { class: 'btn', type: 'button', 'aria-label': '닫기', onclick: closeRefs }, '✕')),
    list));
  return true;
}
window.addEventListener('hashchange', closeRefs);
