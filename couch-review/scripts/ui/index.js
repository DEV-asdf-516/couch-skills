function progressBar() {
  const pct = FILES.length ? (state.reviewed.size / FILES.length) * 100 : 0;
  return el('div', { class: 'progress', role: 'progressbar', 'aria-valuenow': Math.round(pct), 'aria-valuemin': 0, 'aria-valuemax': 100 }, el('i', { style: `width:${pct}%` }));
}

const cmtSortKey = (c) => c.path + c.side + String(c.line).padStart(6, '0');
// 해결 시각은 doneAt 만 본다. 답글 시각까지 보면 해결된 코멘트에 Claude 가 정정만 덧붙여도 최근 반영 묶음으로 올라온다.
// 다시 열렸다 해결되면 해결하는 쪽이 doneAt 을 새로 쓴다.
const resolvedAt = (c) => c.doneAt || c.at || '';
function commentRow(c, expanded) {
  const onPage = BY_ID.has(c.fid) || CTX_BY_ID.has(c.fid);
  const where = `${c.path}:${c.line}${c.side === 'o' ? ' (삭제된 줄)' : ''}`;
  const replyCount = Array.isArray(c.replies) ? c.replies.length : 0;
  const content = el('div', { style: 'min-width:0;display:flex;flex-direction:column;gap:2px' },
    el('div', { class: 'where', text: where }),
    el('div', { class: `body${expanded ? '' : ' clip'}`, text: c.body }),
    expanded && c.replies.length ? el('div', { class: 'cc' }, ...comments.replies(c)) : null);
  const go = onPage
    ? el('a', { class: 'btn go', href: `#${c.fid}-${c.side}${c.line}`, title: '이 줄로 이동', 'aria-label': `${where} 로 이동` })
    : el('span', { class: 'meta', text: '변경 목록에 없음' });
  if (onPage) go.innerHTML = '<svg width="15" height="15" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="M10 13a5 5 0 0 0 7.07 0l3-3a5 5 0 0 0-7.07-7.07l-1.5 1.5"/><path d="M14 11a5 5 0 0 0-7.07 0l-3 3a5 5 0 0 0 7.07 7.07l1.5-1.5"/></svg>';
  if (!c.done) return el(onPage ? 'a' : 'div', { class: 'row', href: onPage ? `#${c.fid}-${c.side}${c.line}` : null }, content, el('span', { class: 'r cc' }, CouchComments.chip(c), el('span', { class: 'meta', text: onPage ? '›' : '변경 목록에 없음' })));
  const toggle = el('button', { type: 'button', class: 'cmt-tog', 'aria-expanded': String(expanded), 'aria-label': expanded ? '접기' : '펼치기',
    onclick: () => { if (expanded) state.cmtOpen.delete(c.id); else state.cmtOpen.add(c.id); renderIndex(); }, text: expanded ? '▾' : '▸' });
  return el('div', { class: 'row resolved fold-row' }, toggle, content,
    el('span', { class: 'r' }, !expanded && replyCount ? el('span', { class: 'meta', text: `답글 ${replyCount}` }) : null, go));
}

function renderIndex() {
  const typing = document.activeElement?.id === 'gfind-q';
  const add = FILES.reduce((s, f) => s + f.add, 0);
  const del = FILES.reduce((s, f) => s + f.del, 0);
  const bar = $('#bar');
  bar.replaceChildren(
    el('div', { class: 'bar-row' },
      el('div', { class: 'bar-title', text: '커밋 전 변경 리뷰' }),
      el('span', { class: 'meta', text: `확인 ${state.reviewed.size}/${FILES.length}` }),
      themeButton()),
    progressBar(),
    el('div', { class: 'meta' },
      `${DATA.branch} · HEAD ${DATA.head} + 작업 트리 · `,
      el('span', { class: 'plus', text: `+${add}` }), ' ', el('span', { class: 'minus', text: `−${del}` }),
      ` · ${fmtTime(DATA.generatedAt)} 기준`),
    el('div', { class: 'bar-row find' },
      el('input', {
        id: 'gfind-q', type: 'search', value: state.gq, placeholder: '모든 파일에서 찾기', 'aria-label': '모든 파일에서 찾기',
        autocomplete: 'off', autocapitalize: 'off', spellcheck: 'false', enterkeyhint: 'search',
        oninput: (e) => { clearTimeout(gsearchTimer); const q = e.target.value; gsearchTimer = setTimeout(() => runGlobalSearch(q), 200); },
        onkeydown: (e) => { if (e.key === 'Escape') { e.target.value = ''; runGlobalSearch(''); } },
      }),
      el('span', { class: 'meta', id: 'gfind-count' })),
  );

  const main = $('#main');
  main.replaceChildren();
  paintNote();

  const openList = state.comments.filter((c) => !c.done);
  const doneList = state.comments.filter((c) => c.done);
  const openCount = openList.length;
  const doneCount = doneList.length;
  const openByFile = new Map();
  for (const { fid } of openList) openByFile.set(fid, (openByFile.get(fid) ?? 0) + 1);
  const tabBtn = (tab, label) => el('button', { type: 'button', class: `btn${state.cmtTab === tab ? ' on' : ''}`, 'aria-pressed': String(state.cmtTab === tab), onclick: () => { state.cmtTab = tab; renderIndex(); }, text: label });
  const cmtSection = el('section', { class: 'group' },
    el('h2', { class: 'with-tabs' }, '코멘트',
      state.comments.length ? el('span', { class: 'tabs' }, tabBtn('all', `전체 ${state.comments.length}`), tabBtn('open', `열림 ${openCount}`), tabBtn('done', `해결됨 ${doneCount}`)) : null));
  const appendOpen = () => {
    const list = el('div', { class: 'list cmt-list' });
    for (const c of [...openList].sort((a, b) => cmtSortKey(a).localeCompare(cmtSortKey(b)))) list.append(commentRow(c, true));
    cmtSection.append(list);
  };
  const appendDone = () => {
    // 한 번의 반영은 같은 doneAt 을 쓰므로 해결 시각이 1분 안쪽인 것끼리만 묶는다. 체인으로 길게 이으면 연달아 한 반영들이 한 묶음으로 뭉친다. 최근 묶음만 펼친다.
    const done = doneList.map((c) => ({ c, t: resolvedAt(c) })).sort((a, b) => b.t.localeCompare(a.t));
    const batches = [];
    for (const item of done) {
      const last = batches[batches.length - 1];
      if (last && Date.parse(last.items[last.items.length - 1].t) - Date.parse(item.t) <= 60 * 1000) last.items.push(item);
      else batches.push({ items: [item] });
    }
    batches.forEach((batch, i) => {
      const key = batch.items[batch.items.length - 1].t;
      const open = state.batchOpen.has(key) ? state.batchOpen.get(key) : i === 0;
      const list = el('div', { class: 'list cmt-list' });
      for (const { c } of batch.items.sort((a, b) => cmtSortKey(a.c).localeCompare(cmtSortKey(b.c)))) list.append(commentRow(c, state.cmtOpen.has(c.id)));
      const box = el('details', { class: `batch${i === 0 ? ' latest' : ''}`, open, ontoggle: (e) => state.batchOpen.set(key, e.target.open) },
        el('summary', {},
          el('span', { class: 'batch-title', text: `${fmtTime(batch.items[0].t)} 해결` }),
          i === 0 ? el('span', { class: 'chip', text: '최근' }) : null,
          el('span', { class: 'meta', text: `${batch.items.length}건` })),
        list);
      cmtSection.append(box);
    });
  };
  if (!state.comments.length) {
    cmtSection.append(el('div', { class: 'empty', text: '아직 코멘트가 없습니다. 파일을 열고 줄을 누르면 그 줄에 코멘트를 남길 수 있습니다.' }));
  } else if (state.cmtTab === 'open') {
    if (openList.length) appendOpen();
    else cmtSection.append(el('div', { class: 'empty', text: '열린 코멘트가 없습니다.' }));
  } else if (state.cmtTab === 'done') {
    if (doneList.length) appendDone();
    else cmtSection.append(el('div', { class: 'empty', text: '해결된 코멘트가 없습니다.' }));
  } else {
    if (openList.length) {
      cmtSection.append(el('h3', { class: 'cmt-sub', text: `열림 ${openList.length}` }));
      appendOpen();
    }
    if (doneList.length) {
      cmtSection.append(el('h3', { class: 'cmt-sub', text: `해결됨 ${doneList.length}` }));
      appendDone();
    }
  }
  main.append(cmtSection);
  main.append(el('section', { class: 'group', id: 'gresults', hidden: true }));
  const fileGroups = el('div', { id: 'filegroups' });
  main.append(fileGroups);

  const groups = new Map();
  for (const f of FILES) {
    const parts = f.path.split('/');
    const top = parts.length === 1 ? '루트' : parts[0] === 'src' && parts.length > 2 ? `src/${parts[1]}/` : parts[0] + '/';
    if (!groups.has(top)) groups.set(top, []);
    groups.get(top).push(f);
  }
  for (const [name, files] of groups) {
    const list = el('div', { class: 'list' });
    const canWrite = state.db && !state.readOnly && !state.bulk;
    const doneCount = files.filter((f) => state.reviewed.has(f.id)).length;
    const groupBox = el('input', { type: 'checkbox', 'aria-label': `${name} 전체 확인`, checked: doneCount === files.length, disabled: !canWrite, onchange: () => toggleGroup(name, files) });
    groupBox.indeterminate = doneCount > 0 && doneCount < files.length;
    for (const f of files) {
      const [dir, base] = splitPath(f.path);
      const n = openByFile.get(f.id) ?? 0;
      const done = state.reviewed.has(f.id);
      const stale = state.stale.has(f.id);
      const box = el('input', { type: 'checkbox', 'aria-label': `${f.path} 확인`, checked: done, disabled: !canWrite, onchange: () => toggleReviewed(f) });
      list.append(el('div', { class: `frow${done ? ' done' : ''}` }, el('label', { class: 'tick' }, box), el('a', { class: `row${done ? ' done' : ''}`, href: `#${f.id}` },
        el('span', { class: `st ${f.status}`, text: f.status, title: { A: '새 파일', M: '수정', D: '삭제' }[f.status] }),
        el('span', { class: 'p' }, el('span', { text: dir }), el('b', { text: base })),
        el('span', { class: 'r' },
          n ? el('span', { class: 'chip', text: `💬${n}` }) : null,
          el('span', { class: 'plus', text: `+${f.add}` }),
          el('span', { class: 'minus', text: `−${f.del}` }),
          stale ? el('span', { class: 'stale', text: '바뀜', title: '확인한 뒤 다시 바뀌었습니다' }) : null))));
    }
    fileGroups.append(el('section', { class: 'group' }, el('h2', { class: 'with-tick' }, el('label', { class: 'tick' }, groupBox), `${name} ${files.length}`,
      state.undo?.name === name ? el('button', { class: 'btn undo', type: 'button', disabled: !canWrite, onclick: undoGroup, text: `되돌리기 ${state.undo.files.length}개` }) : null), list));
  }
  if (state.gq) runGlobalSearch(state.gq);
  if (typing) $('#gfind-q')?.focus();
}

function runGlobalSearch(q) {
  state.gq = q;
  const box = $('#gresults');
  const groupsNode = $('#filegroups');
  const count = $('#gfind-count');
  if (!box) return;
  box.replaceChildren();
  if (!q) {
    box.hidden = true;
    if (groupsNode) groupsNode.hidden = false;
    if (count) count.textContent = '';
    return;
  }
  const needle = q.toLowerCase();
  const list = el('div', { class: 'list' });
  let total = 0;
  let fileCount = 0;
  let remaining = GSEARCH_LIMIT;
  for (const f of FILES) {
    let count = 0;
    const hits = [];
    const hideDel = hidesDel(f);
    for (const h of f.hunks) {
      for (const line of h.lines) {
        if ((hideDel && line[0] === '-') || !line[3].toLowerCase().includes(needle)) continue;
        count++;
        if (hits.length < remaining) hits.push(line);
      }
    }
    if (!count) continue;
    fileCount++;
    total += count;
    if (!hits.length) continue;
    remaining -= hits.length;
    list.append(el('div', { class: 'gfile', text: `${f.path} · ${count}` }));
    for (const [t, o, n, s] of hits) {
      const side = t === '-' ? 'o' : 'n';
      const line = t === '-' ? o : n;
      const text = s.trimStart();
      const at = text.toLowerCase().indexOf(needle);
      const code = el('span', { class: 'gc', text });
      markText(code, [[{ start: at, end: at + needle.length }, 0]]);
      list.append(el('a', {
        class: `ghit${t === '-' ? ' del' : ''}`, href: `#${f.id}-${side}${line}`,
        onclick: () => { state.search = { open: true, q, matches: [], idx: -1 }; },
      }, el('span', { class: 'gn', text: `${t === '-' ? '−' : ''}${line}` }), code));
    }
  }
  if (count) count.textContent = total ? `${total}줄 · ${fileCount}파일` : '없음';
  box.append(el('h2', { text: `"${q}" 검색 결과` }), total ? list : el('div', { class: 'empty', text: '일치하는 줄이 없습니다.' }));
  box.hidden = false;
  if (groupsNode) groupsNode.hidden = true;
}
