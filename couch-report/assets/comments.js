(async () => {
  const main = document.querySelector('main');
  if (!window.claude?.use) return;
  let db;
  try {
    db = await window.claude.use('db');
  } catch (error) {
    const note = document.createElement('p');
    note.setAttribute('role', 'status');
    note.textContent = error?.code === 'not_declared'
      ? '댓글 DB가 선언되지 않았습니다. 게시자에게 DB 연결을 요청하세요.'
      : '댓글 저장소에 연결하지 못했습니다. 새로고침 후 다시 시도하세요.';
    main.before(note);
    return;
  }
  if (!db) return;

  const { el, icon, chip, normalize, toast, CAN_HOVER } = CouchComments;
  document.head.append(el('style', { text: __COUCH_REPORT_COMMENTS_CSS__ }));
  const state = { comments: [], loaded: false, note: '', ready: false, readOnly: false, me: '', owner: false, names: {}, picked: null, sheet: null, tab: 'open' };
  const canWrite = () => state.ready && !state.readOnly;
  const isMine = (entry) => entry.by !== 'Claude' && (entry.uid ? entry.uid === state.me : !state.me);
  const comments = CouchComments.create({
    db: () => db,
    comments: () => state.comments,
    canWrite,
    repaint: () => paint(),
    foldResolved: true,
    author: () => ({ by: '나', ...(state.me ? { uid: state.me } : {}) }),
    nameOf: (entry) => (!entry.uid || entry.uid === state.me ? null : state.names[entry.uid]?.name || '다른 사람'),
    canEdit: isMine,
    canDelete: (entry) => state.owner || isMine(entry),
  });

  const textOf = (block) => {
    const copy = block.cloneNode(true);
    copy.querySelectorAll('.cc, .cc-badge, .copy').forEach((n) => n.remove());
    copy.querySelectorAll('br, dt, dd, tr, td, th, li, pre, caption, figcaption').forEach((n) => n.after(' '));
    return copy.textContent.replace(/\s+/g, ' ').trim().slice(0, 300);
  };
  const blockOf = (anchor) => main.querySelector(`[data-c="${CSS.escape(anchor)}"]`);

  // 표는 줄 사이에 끼울 수 없어 표 뒤에, 제목과 문단은 바로 뒤에, 나머지는 블록 안 끝에 넣는다.
  function place(block, node) {
    const isThread = node.classList.contains('cc-thread');
    const outer = block.closest('.table-wrap') ?? (/^(H[1-6]|P)$/.test(block.tagName) ? block : null);
    if (!outer) {
      const writing = isThread && [...block.children].find((n) => n.classList.contains('cc-composer'));
      if (writing) writing.before(node); else block.append(node);
      return;
    }
    let at = outer;
    while (at.nextElementSibling?.classList.contains('cc-thread')) at = at.nextElementSibling;
    at.after(node);
  }
  const badgeHome = (block) => (block.tagName === 'TR' ? block.cells[0] : block.querySelector('caption, figcaption') ?? block);

  function paint() {
    main.querySelectorAll('.cc-thread, .cc-badge').forEach((n) => n.remove());
    main.querySelectorAll('.cc-has').forEach((n) => n.classList.remove('cc-has'));
    const lost = [];
    const byAnchor = new Map();
    for (const c of state.comments) byAnchor.set(String(c.anchor), [...(byAnchor.get(String(c.anchor)) ?? []), c]);
    for (const [anchor, list] of byAnchor) {
      const block = blockOf(anchor);
      if (!block) { lost.push(...list); continue; }
      const now = textOf(block);
      if (list.some((c) => !c.done)) block.classList.add('cc-has');
      if (comments.isFolded(list)) {
        badgeHome(block).append(comments.badge(list, () => { comments.setFolded(list, false); paint(); }));
        continue;
      }
      place(block, comments.thread(list, {
        title: block.closest('.table-wrap') ? now : null,
        orig: (c) => (c.quote && c.quote !== now ? { label: '코멘트를 남길 때의 내용', text: c.quote } : null),
        onFold: () => { comments.setFolded(list, true); paint(); },
      }));
    }
    if (lost.length) {
      const box = comments.thread(lost, { title: '지금 보고서에 없는 내용에 남긴 코멘트', orig: (c) => (c.quote ? { label: '코멘트를 남길 때의 내용', text: c.quote } : null) });
      (main.querySelector('.meta') ?? main.querySelector('h1')).after(box);
    }
    document.body.classList.toggle('cc-on', canWrite());
    paintFab();
    if (state.sheet) paintSheet();
  }

  const fab = el('button', { class: 'cc-fab', type: 'button', onclick: () => {
    if (state.picked) { const block = state.picked; pick(null); compose(block); return; }
    if (state.sheet) closeSheet(); else openSheet();
  } });
  function paintFab() {
    const open = state.comments.filter((c) => !c.done).length;
    fab.classList.toggle('picked', Boolean(state.picked));
    fab.replaceChildren(icon('bubble', 18), state.picked ? '여기에 코멘트' : open ? `코멘트 ${open}` : '코멘트');
  }
  function pick(block) {
    state.picked?.classList.remove('cc-picked');
    state.picked = block;
    block?.classList.add('cc-picked');
    paintFab();
  }
  function compose(block) {
    const quote = textOf(block);
    comments.compose({ key: block.dataset.c, title: block.closest('.table-wrap') ? quote : null, data: { anchor: block.dataset.c, quote }, place: (node) => place(block, node) });
  }

  function closeSheet() {
    state.sheet?.remove();
    state.sheet = null;
  }
  function openSheet() {
    state.sheet = el('div', { class: 'cc cc-sheet', role: 'dialog', 'aria-label': '코멘트 목록' });
    document.body.append(state.sheet);
    paintSheet();
  }
  function paintSheet() {
    const open = state.comments.filter((c) => !c.done);
    const done = state.comments.filter((c) => c.done);
    const tab = (name, label) => el('button', { class: 'cc-btn', type: 'button', 'aria-pressed': String(state.tab === name), onclick: () => { state.tab = name; paintSheet(); } }, label);
    const order = new Map([...main.querySelectorAll('[data-c]')].map((n, i) => [n.dataset.c, i]));
    const at = (c) => order.get(c.anchor) ?? -1;
    const shown = [...(state.tab === 'open' ? open : done)].sort((a, b) => at(a) - at(b) || String(a.at).localeCompare(String(b.at)));
    const empty = state.note || (!state.loaded ? '코멘트를 불러오는 중입니다.'
      : state.tab === 'done' ? '해결된 코멘트가 없습니다.'
        : canWrite() ? '열린 코멘트가 없습니다. 본문에서 문단, 표의 행, 차트를 누르면 코멘트를 남길 수 있습니다.' : '열린 코멘트가 없습니다.');
    const row = (c) => el('button', { class: 'cc-row', type: 'button', onclick: () => goTo(c) },
      el('span', { class: 'cc-row-top' }, el('span', { class: 'cc-title', text: c.quote || '' }), chip(c)),
      el('span', { class: 'cc-body', text: c.body }));
    const scroll = state.sheet.querySelector('.cc-list')?.scrollTop ?? 0;
    const list = el('div', { class: 'cc-list' }, shown.length ? shown.map(row) : el('p', { class: 'cc-note', text: empty }));
    state.sheet.replaceChildren(
      el('div', { class: 'cc-sheet-head' }, tab('open', `열림 ${open.length}`), tab('done', `해결됨 ${done.length}`), el('span', { class: 'cc-gap' }),
        el('button', { class: 'cc-icon', type: 'button', 'aria-label': '목록 닫기', onclick: closeSheet }, icon('close', 18))),
      list);
    list.scrollTop = scroll;
  }
  function goTo(c) {
    closeSheet();
    const same = state.comments.filter((x) => String(x.anchor) === String(c.anchor));
    if (comments.isFolded(same)) { comments.setFolded(same, false); paint(); }
    const item = main.querySelector(`.cc-item[data-id="${CSS.escape(c.id)}"]`);
    (item ?? blockOf(c.anchor))?.scrollIntoView({ block: 'center' });
  }

  main.addEventListener('click', (e) => {
    if (!canWrite() || e.target.closest('a, button, .cc') || window.getSelection()?.toString()) return;
    const block = e.target.closest('[data-c]');
    if (!block) { pick(null); return; }
    // 터치 화면은 읽다가 스친 손가락에 키보드가 뜨지 않도록 고르기와 쓰기를 나눈다.
    if (CAN_HOVER) compose(block); else pick(state.picked === block ? null : block);
  });
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape') { closeSheet(); pick(null); return; }
    if (e.key !== 'Enter' || !canWrite() || !e.target.matches?.('[data-c]')) return;
    e.preventDefault();
    compose(e.target);
  });

  document.body.append(fab);
  paint();
  const timer = setTimeout(() => { state.note = '코멘트를 아직 불러오지 못했습니다. 연결되면 자동으로 나타납니다.'; paint(); }, 10000);
  let user = null;
  const refreshNames = async () => {
    const entries = state.comments.flatMap((c) => [c, ...c.replies]);
    const ids = [...new Set(entries.map((x) => x.uid).filter((id) => id && id !== state.me))];
    if (!user?.profiles || !ids.length) return;
    try { state.names = await user.profiles(ids); paint(); } catch {}
  };
  db.collection('comments').onSnapshot((snap) => {
    if (!snap.metadata?.fromCache) { clearTimeout(timer); state.loaded = true; state.note = ''; }
    state.comments = snap.docs.map((d) => normalize({ id: d.id, ...d.data() }));
    paint();
    refreshNames();
  }, (error) => {
    clearTimeout(timer);
    state.note = `코멘트 저장소 연결이 끊겼습니다(${error?.code || '오류'}). 페이지를 다시 열어 주세요.`;
    toast(state.note);
    paint();
  });

  const identify = async () => {
    const api = await window.claude.use('user');
    if (!api) return;
    const [me, owner, writable] = await Promise.all([api.id?.(), api.isOwner?.(), api.can?.('data.write')]);
    user = api;
    state.me = me || '';
    state.owner = owner === true;
    state.readOnly = writable === false;
  };
  const identified = identify().catch(() => {});
  await Promise.race([identified, new Promise((done) => setTimeout(done, 8000))]);
  state.ready = true;
  if (!state.readOnly) main.querySelectorAll('[data-c]').forEach((n) => n.setAttribute('tabindex', '0'));
  paint();
  refreshNames();
  identified.then(() => { paint(); refreshNames(); });
})();
