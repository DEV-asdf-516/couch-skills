function foldRanges(lines) {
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
  return ranges;
}
function applyFolds() {
  const diff = $('#diff');
  const f = currentFile();
  if (!diff || !f) return;
  // 좌우 보기는 지운 줄과 새 줄을 번갈아 놓아 DOM 순서가 줄 순서와 다르므로, 숨길 줄은 줄 순서로 정한다.
  const byHunk = new Map();
  for (const node of diff.children) {
    const cls = node.classList;
    if (!cls.contains('ln') && !cls.contains('fold')) continue;
    const h = node.dataset.h;
    if (!byHunk.has(h)) byHunk.set(h, []);
    byHunk.get(h).push([Number(cls.contains('ln') ? node.dataset.i : node.dataset.from), node]);
  }
  for (const [h, nodes] of byHunk) {
    let until = -1;
    for (const [i, node] of nodes.sort((a, b) => a[0] - b[0])) {
      node.hidden = i <= until;
      if (!node.classList.contains('ln')) continue;
      const shut = !node.hidden && node.dataset.end !== undefined && state.collapsed.has(`${f.id}:${h}:${i}`);
      node.classList.toggle('folded', shut);
      if (shut) until = Math.max(until, Number(node.dataset.end));
    }
  }
  let hide = false;
  for (const node of diff.children) {
    const cls = node.classList;
    if (cls.contains('hunk')) hide = false;
    else if (cls.contains('ln') || cls.contains('fold')) hide = node.hidden;
    else if (cls.contains('gap')) node.hidden = (cls.contains('l') ? node.nextElementSibling : node.previousElementSibling).hidden;
    else node.hidden = hide;
  }
  paintReads(f);
}
function toggleFold(f, hi, i) {
  const k = `${f.id}:${hi}:${i}`;
  if (state.collapsed.has(k)) state.collapsed.delete(k); else state.collapsed.add(k);
  applyFolds();
  updateJump();
}
function revealRow(row) {
  const f = currentFile();
  if (!row?.hidden || !f) return;
  const hi = Number(row.dataset.h);
  const i = Number(row.dataset.i);
  for (const [start, end] of state.ranges[hi] || []) {
    if (start < i && i <= end) state.collapsed.delete(`${f.id}:${hi}:${start}`);
  }
  applyFolds();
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
