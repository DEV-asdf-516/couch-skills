function findMatches(f, q) {
  const out = [];
  if (!q) return out;
  const needle = q.toLowerCase();
  const hideDel = hidesDel(f);
  f.hunks.forEach((h, hi) => h.lines.forEach(([t, o, n, s], li) => {
    if (hideDel && t === '-') return;
    const hay = s.toLowerCase();
    for (let at = hay.indexOf(needle); at >= 0; at = hay.indexOf(needle, at + needle.length)) {
      out.push({ hi, li, key: lineKey(t === '-' ? 'o' : 'n', t === '-' ? o : n), start: at, end: at + needle.length });
    }
  }));
  return out;
}
function prepareSearch(f) {
  const search = state.search;
  search.matches = findMatches(f, search.q);
  search.idx = -1;
  search.byKey = new Map();
  search.matches.forEach((m, i) => {
    if (!search.byKey.has(m.key)) search.byKey.set(m.key, []);
    search.byKey.get(m.key).push([m, i]);
  });
  setCurrentMatch();
}
function applyMarks(recolor = false) {
  const f = currentFile();
  const diff = $('#diff');
  if (!f || !diff) return;
  const lang = LANG[ext(f.path)];
  diff.querySelectorAll(recolor ? '.ln' : '.ln.hit').forEach((row) => {
    row.classList.remove('hit');
    row.querySelectorAll('.c').forEach((c) => { c.innerHTML = highlight(row.dataset.code, lang) || ' '; });
  });
  if (state.search.byKey?.size) for (const row of diff.querySelectorAll('.ln')) {
    const list = state.search.byKey.get(row.dataset.key);
    if (!list) continue;
    row.classList.add('hit');
    row.querySelectorAll('.c').forEach((c) => markText(c, list));
  }
  setCurrentMatch();
}
// 하이라이트 span 경계를 넘는 결과도 칠하도록, 줄 전체 기준 위치를 텍스트 노드마다 잘라 감싼다.
function markText(code, list) {
  const walker = document.createTreeWalker(code, NodeFilter.SHOW_TEXT);
  const nodes = [];
  let pos = 0;
  for (let node; (node = walker.nextNode());) { nodes.push([node, pos]); pos += node.data.length; }
  for (const [node, base] of nodes) {
    const end = base + node.data.length;
    const parts = list.filter(([m]) => m.start < end && m.end > base);
    if (!parts.length) continue;
    const frag = document.createDocumentFragment();
    let cursor = 0;
    for (const [m, i] of parts) {
      const a = Math.max(m.start - base, 0);
      const b = Math.min(m.end - base, node.data.length);
      if (a > cursor) frag.append(node.data.slice(cursor, a));
      frag.append(el('mark', { 'data-m': i, class: i === state.search.idx ? 'cur' : null, text: node.data.slice(a, b) }));
      cursor = b;
    }
    if (cursor < node.data.length) frag.append(node.data.slice(cursor));
    node.replaceWith(frag);
  }
}
function setCurrentMatch() {
  document.querySelectorAll('#diff mark.cur').forEach((m) => m.classList.remove('cur'));
  const { q, matches, idx } = state.search;
  const count = $('#find-count');
  if (count) count.textContent = !q ? '' : !matches.length ? '없음' : idx < 0 ? `${matches.length}개` : `${idx + 1}/${matches.length}`;
  if (idx >= 0) document.querySelectorAll(`#diff mark[data-m="${idx}"]`).forEach((m) => m.classList.add('cur'));
}
function goMatch(dir) {
  const f = currentFile();
  const { matches } = state.search;
  if (!f || !matches.length) return;
  let i = state.search.idx;
  if (i < 0) {
    const top = changeTop();
    i = matches.findIndex((m) => fileView.byKey.has(m.key) && lineTop(m.key) >= top - 4);
    if (i < 0) i = 0;
    if (dir < 0) i = (i - 1 + matches.length) % matches.length;
  } else {
    i = (i + dir + matches.length) % matches.length;
  }
  state.search.idx = i;
  const m = matches[i];
  const row = revealLine(m.key, true);
  setCurrentMatch();
  if (row) scrollToRow(row);
}
function runSearch(q) {
  const f = currentFile();
  if (!f) return;
  state.search.q = q;
  prepareSearch(f);
  applyMarks();
  if (state.search.matches.length) goMatch(1);
}
function openSearch() {
  const row = $('#find-row');
  if (!row) return;
  state.search.open = true;
  row.hidden = false;
  $('#find-btn')?.classList.add('on');
  setBarHeight();
  const input = $('#find-q');
  input.focus();
  input.select();
}
function closeSearch() {
  clearTimeout(searchTimer);
  state.search = { open: false, q: '', matches: [], idx: -1 };
  const row = $('#find-row');
  if (row) { row.hidden = true; $('#find-q').value = ''; }
  $('#find-btn')?.classList.remove('on');
  setBarHeight();
  applyMarks();
}
window.addEventListener('keydown', (e) => {
  if (e.key === 'Escape' && $('#refs')) { closeRefs(); return; }
  if ((e.metaKey || e.ctrlKey) && e.key.toLowerCase() === 'f' && currentFile()) {
    e.preventDefault();
    openSearch();
  }
});
