// 줄마다 같은 도구와 이벤트 핸들러를 새로 만들지 않는다.
const rowTemplate = el('div', { tabindex: 0 });
rowTemplate.innerHTML = `<span class="o"></span><span class="n"></span><button type="button" class="bm" aria-label="책갈피">${BOOKMARK_ICON}</button><span class="fd"></span><span class="c"></span>`;
function bindRows(f, diff) {
  diff.addEventListener('keydown', (e) => {
    if (e.key !== 'Enter' || !e.target.matches('.ln')) return;
    const { key, code } = e.target.dataset;
    openComposer(f, key[0], Number(key.slice(1)), code, e.target);
  });
  diff.addEventListener('pointerdown', (e) => {
    const btn = e.target.closest('.rd');
    if (btn && e.button === 0) startReadDrag(f, btn.closest('.ln'), btn, e);
  });
  diff.addEventListener('click', (e) => {
    const row = e.target.closest('.ln');
    if (!row) return;
    const { key, code } = row.dataset;
    if (e.target.closest('.bm')) {
      row.classList.remove('bm-show');
      saveMark(f, 'pin', fileView.pin === key ? null : { key, code, at: new Date().toISOString() });
      return;
    }
    if (e.target.closest('.rd')) {
      if (readDragged) return;
      const keys = spanKeys(f, rowSpan(f, row));
      applyRead(f, keys, !allRead(f, keys), row);
      return;
    }
    if (e.target.closest('.fd.can')) {
      const { hi, i } = lineAt(row);
      toggleFold(f, hi, i);
      return;
    }
    if (NO_HOVER.matches && e.target.closest('.o, .n')) {
      hideLineButtons(row);
      row.classList.toggle('bm-show');
      return;
    }
    hideLineButtons();
    const line = Number(key.slice(1));
    const name = key[0] === 'o' || window.getSelection()?.toString() ? null : wordAt(e.clientX, e.clientY);
    if (!name || !openRefs(f, line, name, row)) openComposer(f, key[0], line, code, row);
  });
}

function renderFile(route) {
  clearTimeout(searchTimer);
  clearTimeout(markTimer);
  state.markArmed = false;
  comments.closeComposer();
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
      f.ctx ? null : el('button', { class: `btn${done ? ' on' : ''}`, id: 'rv-btn', style: `--counts:${2 * String(f.add + f.del).length}ch`, type: 'button', onclick: () => toggleReviewed(f), disabled: !state.db || state.readOnly }, reviewLabel(f)),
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
  paintNote();

  const hideDel = hidesDel(f);
  const split = splits(f);
  const diff = el('div', { class: `diff${state.wrap || split ? '' : ' nowrap'}${split ? ' split' : ''}${hideDel ? ' nodel' : ''}`, id: 'diff' });
  const maxLine = f.hunks.reduce((max, h) => Math.max(max, h.lines.length, h.lines.at(-1)?.[1] || 0, h.lines.at(-1)?.[2] || 0), 0);
  if (maxLine >= 1000) diff.style.setProperty('--num', (String(maxLine).length + .4) + 'ch');
  const lang = LANG[ext(f.path)];
  const keep = new Set(state.comments.filter((c) => c.fid === f.id).map((c) => lineKey(c.side, c.line)));
  if (route.line) keep.add(lineKey(route.side, route.line));
  const pinAt = resolveMark(f, state.marks[f.id]?.pin);
  if (pinAt) keep.add(pinAt.key);
  state.ranges = f.hunks.map((h) => foldRanges(h.lines));
  const makeRow = ({ hi, i, key, chg, delmark, folded, hidden }) => {
    const [t, o, n, s] = f.hunks[hi].lines[i];
    const row = rowTemplate.cloneNode(true);
    row.className = `ln${t === '+' ? ' add' : t === '-' ? ' del' : ''}${chg ? ' chg' : ''}${delmark ? ' delmark' : ''}${folded ? ' folded' : ''}`;
    row.id = `${f.id}-${key}`;
    if (hidden) row.hidden = true;
    row.dataset.key = key;
    row.dataset.code = s;
    row.dataset.h = hi;
    row.dataset.i = i;
    const [oldNumber, newNumber, , fd, code] = row.children;
    oldNumber.textContent = o || '';
    newNumber.textContent = n || '';
    if (key === fileView.pin) row.classList.add('pin');
    if (key === fileView.auto) row.classList.add('readmark');
    if (key === fileView.flash) row.classList.add('flash');
    const read = !f.ctx && readButton(f, row);
    if (read) row.append(read);
    if (state.ranges[hi].has(i)) {
      fd.classList.add('can');
      fd.setAttribute('aria-label', '접기/펴기');
    }
    code.innerHTML = highlight(s, lang) || ' ';
    const matches = state.search.byKey?.get(key);
    if (matches) {
      row.classList.add('hit');
      markText(code, matches);
    }
    if (split && t === ' ') { const mirror = code.cloneNode(true); mirror.classList.add('mirror'); row.append(mirror); }
    return row;
  };
  fileView = { f, diff, keep, makeRow };
  bindRows(f, diff);
  main.append(diff);
  main.append(el('div', { class: 'jump', id: 'jump' },
    el('button', { class: 'btn', type: 'button', 'aria-label': '이전 변경', onclick: () => jumpChange(-1) }, '↑'),
    el('span', { class: 'meta', id: 'jump-count' }),
    el('button', { class: 'btn', type: 'button', 'aria-label': '다음 변경', onclick: () => jumpChange(1) }, '↓')));
  setBarHeight();
  prepareSearch(f);
  buildBlocks();
  paintMarks(f);
  if (!f.ctx) main.append(el('div', { class: 'pager' },
    el('a', { class: 'btn', href: prev ? `#${prev.id}` : '#', 'aria-disabled': prev ? null : 'true' }, prev ? `‹ ${splitPath(prev.path)[1]}` : '처음'),
    el('a', { class: 'btn', href: next ? `#${next.id}` : '#', 'aria-disabled': next ? null : 'true' }, next ? `${splitPath(next.path)[1]} ›` : '마지막')));

  if (route.line) {
    if (!jumpToLine(route)) mountBlock(0);
  } else if (route.anchor) {
    const { key, hi, i, top } = route.anchor;
    const near = mountLine(key) || nearestRow(hi, i);
    if (near) window.scrollBy(0, near.getBoundingClientRect().top - top);
    else mountBlock(0);
  } else if (!goToMark(f)) {
    const first = state.full && mountLine(fileView.changes[0]);
    if (first) scrollToRow(first, 'start');
    else { mountBlock(0); window.scrollTo(0, 0); }
  }
  scheduleViewport();
  updateJump();
}

function jumpToLine({ side, line }) {
  const key = lineKey(side, line);
  const row = revealLine(key);
  if (!row) return false;
  clearTimeout(markTimer);
  state.markArmed = false;
  $('#diff .ln.flash')?.classList.remove('flash');
  fileView.flash = key;
  scrollToRow(row);
  row.classList.add('flash');
  return true;
}

function setBarHeight() {
  document.documentElement.style.setProperty('--bar-h', `${$('#bar').offsetHeight + 12}px`);
}
function currentFile() {
  const route = parseHash();
  return route.view === 'file' ? fileById(route.fid) : null;
}
