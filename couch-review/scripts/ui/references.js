// 심볼 이름으로 후보를 좁힌 뒤 누른 파일·줄이 실제로 들어 있는 항목을 고른다.
const REFS = DATA.refs;
const unpackRefs = (packed) => (packed ? packed.split('|').map((g) => {
  const [p, lines] = g.split(':');
  return [Number(p), lines.split(',').map(Number)];
}) : []);
// 파일·줄마다 문자열 키를 만들지 않는다. 같은 줄의 동명 심볼은 열 정보가 없어 모두 후보로 남긴다.
const REF_NAMES = new Map();
REFS?.symbols.forEach(([name], i) => {
  if (!REF_NAMES.has(name)) REF_NAMES.set(name, []);
  REF_NAMES.get(name).push(i);
});
const REF_PATH = new Map(REFS?.paths.map((p, i) => [p, i]) ?? []);
function symbolsAt(p, line, name) {
  const candidates = REF_NAMES.get(name);
  if (!candidates) return [];
  const here = (packed) => {
    if (!packed) return false;
    const group = packed.indexOf(`|${p}:`);
    if (group < 0 && !packed.startsWith(p + ':')) return false;
    const from = packed.indexOf(':', group + 1) + 1;
    const end = packed.indexOf('|', from);
    return (',' + packed.slice(from, end < 0 ? undefined : end) + ',').includes(`,${line},`);
  };
  return candidates.filter((i) => here(REFS.symbols[i][1]) || here(REFS.symbols[i][2])).reverse();
}
function newLineText(f, line) {
  const direct = f.hunks[0]?.lines[line - 1];
  if (direct?.[2] === line) return direct[3];
  const at = linePosition(f, 'n' + line);
  return at ? f.hunks[at.hi].lines[at.i][3] : '';
}
function wordAt(x, y) {
  let node = null;
  let offset = 0;
  if (document.caretPositionFromPoint) { const pos = document.caretPositionFromPoint(x, y); node = pos?.offsetNode; offset = pos?.offset ?? 0; }
  else if (document.caretRangeFromPoint) { const range = document.caretRangeFromPoint(x, y); node = range?.startContainer; offset = range?.startOffset ?? 0; }
  const code = node?.parentElement?.closest('.c');
  if (!code || node.nodeType !== Node.TEXT_NODE) return null;
  // 검색 표시나 구문 강조가 이름을 여러 텍스트 노드로 나눠도 한 단어로 읽는다.
  const range = document.createRange();
  range.setStart(code, 0);
  range.setEnd(node, offset);
  offset = range.toString().length;
  const text = code.textContent;
  const isWord = (ch) => /[\p{ID_Continue}$#]/u.test(ch ?? '');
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
  let matches = symbolsAt(p, line, name);
  if (!matches.length && name.startsWith('#')) matches = symbolsAt(p, line, name.slice(1));
  if (!matches.length) return false;
  closeRefs();
  const symbol = REFS.symbols[matches[0]][0];
  const groupsFor = (column) => {
    const groups = matches.flatMap((i) => unpackRefs(REFS.symbols[i][column]));
    if (matches.length === 1) return groups;
    const combined = new Map();
    for (const [path, lines] of groups) {
      if (!combined.has(path)) combined.set(path, new Set());
      for (const n of lines) combined.get(path).add(n);
    }
    return [...combined].map(([path, lines]) => [path, [...lines].sort((a, b) => a - b)]);
  };
  // 지금 파일, 페이지에 있는 파일, 나머지 순.
  const rank = (gp) => (gp === p ? 0 : BY_PATH.has(REFS.paths[gp]) ? 1 : 2);
  const order = (groups) => groups.sort((x, y) => rank(x[0]) - rank(y[0]) || REFS.paths[x[0]].localeCompare(REFS.paths[y[0]]));
  const count = (groups) => groups.reduce((sum, [, lines]) => sum + lines.length, 0);
  const d = order(groupsFor(1));
  const r = order(groupsFor(2));
  const list = el('div', { class: 'refs-list' });
  if (matches.length > 1) list.append(el('div', { class: 'refs-file', text: `이 줄에 같은 이름이 있어 대상 ${matches.length}개의 정의와 사용처를 함께 표시합니다.` }));
  list.addEventListener('click', (e) => {
    const link = e.target.closest('a.refs-row');
    if (!link || e.button || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey) return;
    e.preventDefault();
    navigate(link.hash, '#' + row.id);
  });
  function* rows() {
    for (const [title, groups] of [[`정의 ${count(d)}`, d], [`사용 ${count(r)}`, r]]) {
      if (!groups.length) continue;
      yield el('h3', { text: title });
      for (const [gp, lines] of groups) {
        const path = REFS.paths[gp];
        const target = BY_PATH.get(path);
        yield el('div', { class: 'refs-file', text: target && !target.ctx ? path : `${path} (변경 없음)` });
        for (const l of lines) {
          const text = (target ? newLineText(target, l) : REFS.snippets[gp]?.[l] ?? '').trim();
          const kids = [el('span', { class: 'n', text: l }), el('code', { text })];
          yield target
            ? el('a', { class: `refs-row${gp === p && l === line ? ' here' : ''}`, href: `#${target.id}-n${l}` }, ...kids)
            : el('div', { class: 'refs-row off' }, ...kids);
        }
      }
    }
  }
  // 첫 화면에는 정의부터 보여 주고, 긴 사용 목록은 끝에 가까워질 때 더 그린다.
  const pending = rows();
  const more = el('button', { type: 'button', class: 'btn', onclick: appendRows }, '참조 더 보기');
  let item = pending.next();
  function appendRows() {
    more.remove();
    for (let n = 0; n < 40 && !item.done; n++) {
      list.append(item.value);
      item = pending.next();
    }
    if (!item.done) list.append(more);
  }
  appendRows();
  list.addEventListener('scroll', () => {
    if (more.isConnected && list.scrollTop + list.clientHeight >= list.scrollHeight - 300) appendRows();
  }, { passive: true });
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
