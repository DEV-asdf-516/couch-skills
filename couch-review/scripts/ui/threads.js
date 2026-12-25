function paintThreads(f) {
  const diff = $('#diff');
  if (!diff) return;
  diff.querySelectorAll('.cc-thread').forEach((n) => n.remove());
  diff.querySelectorAll('.ln.has-cmt').forEach((n) => n.classList.remove('has-cmt'));
  diff.querySelectorAll('.ln > .cc-badge').forEach((n) => n.remove());
  const mine = state.comments.filter((c) => c.fid === f.id);
  const byKey = new Map();
  for (const c of mine) {
    const k = lineKey(c.side, c.line);
    if (!byKey.has(k)) byKey.set(k, []);
    byKey.get(k).push(c);
  }
  const lost = [];
  for (const [k, list] of byKey) {
    const row = diff.querySelector(`.ln[data-key="${k}"]`);
    if (!row) { lost.push(...list); continue; }
    row.classList.add('has-cmt');
    if (comments.isFolded(list)) {
      row.append(comments.badge(list, () => { comments.setFolded(list, false); paintThreads(f); }));
      continue;
    }
    const end = rowEnd(row);
    const anchor = end.nextElementSibling?.classList.contains('cc-composer') ? end.nextElementSibling : end;
    anchor.after(comments.thread(list, {
      orig: (c) => (typeof c.code === 'string' && c.code !== row.dataset.code ? { label: '원래 줄(그 뒤 바뀜)', text: c.code, code: true } : null),
      onFold: () => { comments.setFolded(list, true); paintThreads(f); },
    }));
  }
  if (lost.length) diff.prepend(comments.thread(lost, {
    title: '이 diff 에서 줄을 찾지 못한 코멘트',
    orig: (c) => (typeof c.code === 'string' ? { label: `${c.side === 'o' ? '삭제 줄 ' : ''}${c.line}행`, text: c.code, code: true } : null),
  }));
  applyFolds();
}

function openComposer(f, side, line, code, row) {
  comments.compose({
    key: `${f.id}-${lineKey(side, line)}`,
    title: `${side === 'o' ? '삭제된 ' : ''}${line}행`,
    data: { fid: f.id, path: f.path, side, line, code },
    place: (node) => rowEnd(row).after(node),
  });
}
