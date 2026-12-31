const rangeCache = new WeakMap();
function foldRanges(lines) {
  if (rangeCache.has(lines)) return rangeCache.get(lines);
  const ranges = new Map();
  const stack = [];
  let prev = -1;
  const close = (d) => {
    while (stack.length && stack[stack.length - 1].d >= d) {
      const top = stack.pop();
      if (prev > top.i) ranges.set(top.i, prev);
    }
  };
  lines.forEach(([, , , s], i) => {
    if (!s.trim()) return;
    const d = s.match(/^[ \t]*/)[0].replace(/\t/g, '  ').length;
    close(d);
    stack.push({ i, d });
    prev = i;
  });
  close(-1);
  rangeCache.set(lines, ranges);
  return ranges;
}
// 링크로 연 줄은 접힌 상위 블록만 열고, 변경 주변 보기에서도 사라지지 않게 한다.
function revealLine(key, expand = false) {
  const row = mountLine(key);
  if (row) return row;
  const { f, keep } = fileView;
  const at = linePosition(f, key);
  if (!at) return null;
  for (const [start, end] of state.ranges[at.hi]) {
    if (start < at.i && at.i <= end) state.collapsed.delete(`${f.id}:${at.hi}:${start}`);
  }
  if (expand && !state.full) {
    const fold = fileView.rows.find((r) => r.hi === at.hi && r.from <= at.i && at.i < r.to);
    if (fold) keepContext(fold);
  }
  keep.add(key);
  buildBlocks();
  return mountLine(key);
}
function toggleFold(f, hi, i) {
  const k = `${f.id}:${hi}:${i}`;
  const key = keyOf(f.hunks[hi].lines[i]);
  const top = mountLine(key).getBoundingClientRect().top;
  if (state.collapsed.has(k)) state.collapsed.delete(k); else state.collapsed.add(k);
  rebuildAt(key, top);
}
function keepContext({ hi, from, to }) {
  const lines = fileView.f.hunks[hi].lines;
  for (let i = from; i < to; i++) fileView.keep.add(keyOf(lines[i]));
}
function expandContext(fold, button) {
  keepContext(fold);
  rebuildAt(keyOf(fileView.f.hunks[fold.hi].lines[fold.from]), button.getBoundingClientRect().top);
}
function rebuildAt(key, top) {
  buildBlocks();
  const anchor = mountLine(key);
  if (anchor) window.scrollBy(0, anchor.getBoundingClientRect().top - top);
  fillViewport();
  updateJump();
}
function visibleLines(lines, keep) {
  if (state.full || lines.every(([t]) => t === ' ')) return lines.map(() => true);
  const near = new Array(lines.length).fill(Infinity);
  let last = -Infinity;
  for (let i = 0; i < lines.length; i++) {
    if (lines[i][0] !== ' ') last = i;
    near[i] = i - last;
  }
  last = Infinity;
  for (let i = lines.length - 1; i >= 0; i--) {
    if (lines[i][0] !== ' ') last = i;
    near[i] = Math.min(near[i], last - i);
  }
  return lines.map(([t, o, n], i) => near[i] <= FOLD_CONTEXT || keep.has(lineKey(t === '-' ? 'o' : 'n', t === '-' ? o : n)));
}
