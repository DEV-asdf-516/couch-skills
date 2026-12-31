// 늦게 도착한 댓글도 변경 주변 보기나 삭제 줄 숨김에서 빠지지 않도록 한다.
function refreshThreads(f) {
  let changed = false;
  if (!state.full || hidesDel(f)) for (const c of state.comments) {
    if (c.fid !== f.id) continue;
    const key = lineKey(c.side, c.line);
    if (fileView.keep.has(key) || fileView.byKey.has(key) || !linePosition(f, key)) continue;
    fileView.keep.add(key);
    changed = true;
  }
  if (!changed) { paintThreads(f); return; }
  const row = firstVisibleRow();
  rebuildAt(row?.dataset.key, row?.getBoundingClientRect().top);
}
function paintThreads(f, block) {
  const diff = fileView.diff;
  if (!block) {
    diff.querySelectorAll('.cc-thread, .ln > .cc-badge').forEach((n) => n.remove());
    diff.querySelectorAll('.ln.has-cmt').forEach((n) => n.classList.remove('has-cmt'));
    fileView.threads = new Map();
    for (const c of state.comments) {
      if (c.fid !== f.id) continue;
      const key = lineKey(c.side, c.line);
      if (!fileView.threads.has(key)) fileView.threads.set(key, []);
      fileView.threads.get(key).push(c);
    }
  }
  const lost = [];
  for (const [k, list] of fileView.threads) {
    const row = document.getElementById(`${f.id}-${k}`);
    if (!row) {
      if (!block && !linePosition(f, k)) lost.push(...list);
      continue;
    }
    if (block && !block.contains(row)) continue;
    row.classList.add('has-cmt');
    if (comments.isFolded(list)) {
      row.append(comments.badge(list, () => { comments.setFolded(list, false); paintThreads(f); }));
      continue;
    }
    const end = rowEnd(row);
    const anchor = end.nextElementSibling?.classList.contains('cc-composer') ? end.nextElementSibling : end;
    const thread = comments.thread(list, {
      orig: (c) => (typeof c.code === 'string' && c.code !== row.dataset.code ? { label: '원래 줄(그 뒤 바뀜)', text: c.code, code: true } : null),
      onFold: () => { comments.setFolded(list, true); paintThreads(f); },
    });
    thread.hidden = row.hidden;
    anchor.after(thread);
  }
  if (lost.length) diff.prepend(comments.thread(lost, {
    title: '이 diff 에서 줄을 찾지 못한 코멘트',
    orig: (c) => (typeof c.code === 'string' ? { label: `${c.side === 'o' ? '삭제 줄 ' : ''}${c.line}행`, text: c.code, code: true } : null),
  }));
}

function openComposer(f, side, line, code, row) {
  comments.compose({
    key: `${f.id}-${lineKey(side, line)}`,
    title: `${side === 'o' ? '삭제된 ' : ''}${line}행`,
    data: { fid: f.id, path: f.path, side, line, code },
    place: (node) => { node.dataset.key = row.dataset.key; rowEnd(row).after(node); },
  });
}
