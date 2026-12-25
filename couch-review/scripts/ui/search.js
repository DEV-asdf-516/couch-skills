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
function applyMarks() {
  const f = currentFile();
  const diff = $('#diff');
  if (!f || !diff) return;
  const lang = LANG[ext(f.path)];
  diff.querySelectorAll('.ln.hit').forEach((row) => {
    row.classList.remove('hit');
    row.querySelectorAll('.c').forEach((c) => { c.innerHTML = highlight(row.dataset.code, lang) || ' '; });
  });
  const byKey = new Map();
  state.search.matches.forEach((m, i) => {
    if (!byKey.has(m.key)) byKey.set(m.key, []);
    byKey.get(m.key).push([m, i]);
  });
  for (const [key, list] of byKey) {
    const row = document.getElementById(`${f.id}-${key}`);
    if (!row) continue;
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
      frag.append(el('mark', { 'data-m': i, text: node.data.slice(a, b) }));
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
    i = matches.findIndex((m) => {
      const row = document.getElementById(`${f.id}-${m.key}`);
      return row && row.getBoundingClientRect().top >= top - 4;
    });
    if (i < 0) i = 0;
    if (dir < 0) i = (i - 1 + matches.length) % matches.length;
  } else {
    i = (i + dir + matches.length) % matches.length;
  }
  state.search.idx = i;
  const m = matches[i];
  if (!document.getElementById(`${f.id}-${m.key}`)) {
    [...document.querySelectorAll(`#diff .fold[data-h="${m.hi}"]`)]
      .find((fold) => Number(fold.dataset.from) <= m.li && m.li < Number(fold.dataset.to))
      ?.click();
  }
  revealRow(document.getElementById(`${f.id}-${m.key}`));
  setCurrentMatch();
  document.getElementById(`${f.id}-${m.key}`)?.scrollIntoView({ block: 'center' });
}
function runSearch(q) {
  const f = currentFile();
  if (!f) return;
  state.search.q = q;
  state.search.matches = findMatches(f, q);
  state.search.idx = -1;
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
