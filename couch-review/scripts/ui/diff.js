function renderFile(route) {
  const idx = BY_ID.get(route.fid);
  const f = fileById(route.fid);
  const cycles = !f.ctx && FILES.length > 1;
  const prev = cycles ? FILES[(idx - 1 + FILES.length) % FILES.length] : null;
  const next = cycles ? FILES[(idx + 1) % FILES.length] : null;
  const done = state.reviewed.has(f.id);

  const bar = $('#bar');
  bar.replaceChildren(
    el('div', { class: 'bar-row tools' },
      el('a', { class: 'btn', href: '#', 'aria-label': '파일 목록' }, '‹ 목록'),
      f.ctx ? el('button', { class: 'btn', type: 'button', onclick: goBack }, '‹ 뒤로') : null,
      el('span', { class: 'meta', text: f.ctx ? '변경 없음' : `${idx + 1}/${FILES.length}` }),
      el('span', { style: 'flex:1' }),
      el('button', { class: `btn${state.search.open ? ' on' : ''}`, id: 'find-btn', type: 'button', onclick: openSearch }, '찾기'),
      el('button', { class: `btn${state.full ? ' on' : ''}`, type: 'button', onclick: toggleFull, title: '끄면 바뀐 곳 주변만 보입니다' }, '전체'),
      canSplit(f) ? el('button', { class: `btn${state.split ? ' on' : ''}`, type: 'button', onclick: toggleSplit, title: '지운 줄은 왼쪽, 새 줄은 오른쪽에 나란히 봅니다' }, '좌우') : null,
      splits(f) ? null : el('button', { class: `btn${state.wrap ? ' on' : ''}`, type: 'button', onclick: toggleWrap }, '줄바꿈'),
      f.status === 'D' || f.ctx || splits(f) ? null : el('button', { class: `btn${state.del ? ' on' : ''}`, type: 'button', onclick: toggleDel, title: '끄면 지운 줄 자리에 빨간 선만 남습니다' }, '지운 줄'),
      themeButton(),
      el('button', { class: 'btn', id: 'pin-btn', type: 'button', hidden: !resolveMark(f, state.marks[f.id]?.pin), onclick: () => goToMark(f, 'pin') }, '책갈피'),
      f.ctx ? null : el('button', { class: `btn${done ? ' on' : ''}`, id: 'rv-btn', type: 'button', onclick: () => toggleReviewed(f), disabled: !state.db || state.readOnly }, reviewLabel(f)),
    ),
    el('div', { class: 'bar-row' },
      el('span', { class: `st ${f.status}`, text: f.status }),
      el('span', { class: 'bar-path', text: f.path }),
      el('span', { class: 'meta' }, el('span', { class: 'plus', text: `+${f.add}` }), ' ', el('span', { class: 'minus', text: `−${f.del}` }))),
    el('div', { class: 'bar-row find', id: 'find-row', hidden: !state.search.open },
      el('input', {
        id: 'find-q', type: 'search', value: state.search.q, placeholder: '이 파일에서 찾기', 'aria-label': '이 파일에서 찾기',
        autocomplete: 'off', autocapitalize: 'off', spellcheck: 'false', enterkeyhint: 'search',
        oninput: (e) => { clearTimeout(searchTimer); const q = e.target.value; searchTimer = setTimeout(() => runSearch(q), 150); },
        onkeydown: (e) => {
          if (e.key === 'Enter') {
            e.preventDefault();
            clearTimeout(searchTimer);
            if (e.target.value !== state.search.q) runSearch(e.target.value); else goMatch(e.shiftKey ? -1 : 1);
          } else if (e.key === 'Escape') closeSearch();
        },
      }),
      el('span', { class: 'meta', id: 'find-count' }),
      el('button', { class: 'btn', type: 'button', 'aria-label': '이전 결과', onclick: () => goMatch(-1) }, '↑'),
      el('button', { class: 'btn', type: 'button', 'aria-label': '다음 결과', onclick: () => goMatch(1) }, '↓'),
      el('button', { class: 'btn', type: 'button', 'aria-label': '찾기 닫기', onclick: closeSearch }, '✕')),
    progressBar(),
  );

  const main = $('#main');
  main.replaceChildren();
  if (state.dbNote) main.append(el('div', { class: `note${state.readOnly ? ' warn' : ''}`, text: state.dbNote }));

  const hideDel = hidesDel(f);
  const split = splits(f);
  const diff = el('div', { class: `diff${state.wrap || split ? '' : ' nowrap'}${split ? ' split' : ''}${hideDel ? ' nodel' : ''}`, id: 'diff' });
  if (f.binary) diff.append(el('div', { class: 'hunk', text: '바이너리 파일이라 내용을 보여 주지 않습니다.' }));
  if (f.gone) diff.append(el('div', { class: 'hunk', text: '작업 트리에 이 파일이 없습니다(이름이 바뀌었거나 지워짐). 남은 코멘트만 보여 줍니다.' }));
  const lang = LANG[ext(f.path)];
  const keep = new Set(state.comments.filter((c) => c.fid === f.id).map((c) => lineKey(c.side, c.line)));
  if (route.line) keep.add(lineKey(route.side, route.line));
  const pinAt = resolveMark(f, state.marks[f.id]?.pin);
  if (pinAt) keep.add(pinAt.key);
  clearTimeout(markTimer);
  state.markArmed = false;
  state.ranges = f.hunks.map((h) => foldRanges(h.lines));
  const makeRow = (lines, i, hi) => {
    const [t, o, n, s] = lines[i];
    const side = t === '-' ? 'o' : 'n';
    const line = t === '-' ? o : n;
    let k = i - 1;
    if (hideDel) while (k >= 0 && lines[k][0] === '-') k--;
    const delmark = k < i - 1;
    const chg = (t !== ' ' || delmark) && (k < 0 || lines[k][0] === ' ');
    const row = el('div', {
      class: `ln${t === '+' ? ' add' : t === '-' ? ' del' : ''}${chg ? ' chg' : ''}${delmark ? ' delmark' : ''}`,
      id: `${f.id}-${side}${line}`,
      'data-key': lineKey(side, line),
      'data-code': s,
      'data-h': hi,
      'data-i': i,
      'data-end': state.ranges[hi].get(i),
      tabindex: 0,
    },
      el('span', { class: 'o', text: o || '' }),
      el('span', { class: 'n', text: n || '' }),
      el('button', {
        class: 'bm', type: 'button', 'aria-label': '책갈피',
        onkeydown: (e) => e.stopPropagation(),
        onclick: (e) => {
          e.stopPropagation();
          row.classList.remove('bm-show');
          const key = lineKey(side, line);
          const on = resolveMark(f, state.marks[f.id]?.pin)?.key !== key;
          saveMark(f, 'pin', on ? { key, code: s, at: new Date().toISOString() } : null);
        },
      }));
    row.lastChild.innerHTML = BOOKMARK_ICON;
    if (readIds(f).has(lineKey(side, line))) row.append(readButton(f, lineKey(side, line), row));
    const end = state.ranges[hi].get(i);
    const fd = el('span', { class: `fd${end === undefined ? '' : ' can'}`, 'aria-label': end === undefined ? null : '접기/펴기' });
    if (end !== undefined) fd.addEventListener('click', (e) => { e.stopPropagation(); toggleFold(f, hi, i); });
    row.append(fd);
    const code = el('span', { class: 'c' });
    code.innerHTML = highlight(s, lang) || ' ';
    row.append(code);
    if (split && t === ' ') { const mirror = code.cloneNode(true); mirror.classList.add('mirror'); row.append(mirror); }
    row.addEventListener('click', (e) => {
      if (NO_HOVER.matches && e.target.closest('.o, .n')) {
        hideLineButtons(row);
        row.classList.toggle('bm-show');
        return;
      }
      hideLineButtons();
      const name = t === '-' || window.getSelection()?.toString() ? null : wordAt(e.clientX, e.clientY);
      if (!name || !openRefs(f, line, name, row)) openComposer(f, side, line, s, row);
    });
    row.addEventListener('keydown', (e) => { if (e.key === 'Enter') openComposer(f, side, line, s, row); });
    return row;
  };
  for (const [hi, h] of f.hunks.entries()) {
    if (f.hunks.length > 1 || h.lines[0]?.[2] > 1 || h.lines[0]?.[1] > 1) diff.append(el('div', { class: 'hunk', text: `${h.h} ${h.ctx}` }));
    const lines = h.lines;
    const visible = visibleLines(lines, keep);
    for (let i = 0; i < lines.length;) {
      if (visible[i] && split && lines[i][0] !== ' ') {
        let j = i;
        while (j < lines.length && lines[j][0] !== ' ') j++;
        const dels = [];
        const adds = [];
        for (let k = i; k < j; k++) (lines[k][0] === '-' ? dels : adds).push(k);
        for (let k = 0; k < Math.max(dels.length, adds.length); k++) {
          diff.append(dels[k] === undefined ? el('div', { class: 'gap l', 'aria-hidden': 'true' }) : makeRow(lines, dels[k], hi));
          diff.append(adds[k] === undefined ? el('div', { class: 'gap r', 'aria-hidden': 'true' }) : makeRow(lines, adds[k], hi));
        }
        i = j;
        continue;
      }
      if (visible[i]) {
        const [t, o] = lines[i];
        if (!hideDel || t !== '-' || keep.has(lineKey('o', o))) diff.append(makeRow(lines, i, hi));
        i++;
        continue;
      }
      let j = i;
      while (j < lines.length && !visible[j]) j++;
      const from = i;
      const to = j;
      const fold = el('button', { class: 'fold', type: 'button', 'data-h': hi, 'data-from': from, 'data-to': to }, `⋯ 바뀌지 않은 ${to - from}줄 펼치기`);
      fold.addEventListener('click', () => {
        fold.replaceWith(...lines.slice(from, to).map((ln, k) => makeRow(lines, from + k, hi)));
        applyFolds();
        if (state.search.q) applyMarks();
        updateJump();
      });
      diff.append(fold);
      i = j;
    }
  }
  main.append(diff);
  main.append(el('div', { class: 'jump', id: 'jump' },
    el('button', { class: 'btn', type: 'button', 'aria-label': '이전 변경', onclick: () => jumpChange(-1) }, '↑'),
    el('span', { class: 'meta', id: 'jump-count' }),
    el('button', { class: 'btn', type: 'button', 'aria-label': '다음 변경', onclick: () => jumpChange(1) }, '↓')));
  setBarHeight();
  state.search.matches = findMatches(f, state.search.q);
  state.search.idx = -1;
  applyMarks();
  if (!f.ctx) main.append(el('div', { class: 'pager' },
    el('a', { class: 'btn', href: prev ? `#${prev.id}` : '#', 'aria-disabled': prev ? null : 'true' }, prev ? `‹ ${splitPath(prev.path)[1]}` : '처음'),
    el('a', { class: 'btn', href: next ? `#${next.id}` : '#', 'aria-disabled': next ? null : 'true' }, next ? `${splitPath(next.path)[1]} ›` : '마지막')));

  comments.closeComposer();
  paintThreads(f);
  paintMarks(f);
  paintReads(f);

  if (route.line) {
    const target = document.getElementById(`${f.id}-${route.side}${route.line}`);
    if (target) {
      revealRow(target);
      requestAnimationFrame(() => { target.scrollIntoView({ block: 'center' }); target.classList.add('flash'); });
    }
  } else if (route.keepScroll !== undefined || !goToMark(f)) {
    const first = state.full && $('#diff .ln.chg');
    if (first && route.keepScroll === undefined) requestAnimationFrame(() => { first.scrollIntoView({ block: 'start' }); updateJump(); });
    else window.scrollTo(0, 0);
  }
  updateJump();
}

function setBarHeight() {
  document.documentElement.style.setProperty('--bar-h', `${$('#bar').offsetHeight + 12}px`);
}
function currentFile() {
  const route = parseHash();
  return route.view === 'file' ? fileById(route.fid) : null;
}
