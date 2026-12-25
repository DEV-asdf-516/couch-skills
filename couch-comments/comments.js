const CouchComments = (() => {
  const CSS = __COUCH_COMMENTS_CSS__;
  const ICONS = {
    bubble: '<path d="M4 5h16v11H10l-4 4v-4H4z"/>',
    check: '<path d="M5 12.5l4.5 4.5L19 7.5"/>',
    pen: '<path d="M4 20l1-4.5L16.5 4l3.5 3.5L8.5 19zM14 6.5l3.5 3.5"/>',
    trash: '<path d="M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13M10 11v5M14 11v5"/>',
    fold: '<path d="M6 15l6-6 6 6"/>',
    close: '<path d="M6 6l12 12M18 6L6 18"/>',
  };
  const TURN = { waiting: '반영 대기', answered: '답변 도착', done: '해결됨' };
  const FOLD_STORE = 'threadFold';
  const CAN_HOVER = window.matchMedia('(hover: hover)').matches;

  const el = (tag, attrs = {}, ...kids) => {
    const node = document.createElement(tag);
    for (const [k, v] of Object.entries(attrs)) {
      if (v === undefined || v === null || v === false) continue;
      if (k === 'class') node.className = v;
      else if (k === 'text') node.textContent = v;
      else if (k.startsWith('on')) node.addEventListener(k.slice(2), v);
      else node.setAttribute(k, v === true ? '' : v);
    }
    for (const kid of kids.flat()) if (kid !== null && kid !== undefined && kid !== false) node.append(kid);
    return node;
  };
  const icon = (name, size = 16) => {
    const box = document.createElement('template');
    box.innerHTML = `<svg width="${size}" height="${size}" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true">${ICONS[name]}</svg>`;
    return box.content.firstChild;
  };
  const store = {
    get: (key) => { try { return localStorage.getItem(key); } catch { return null; } },
    set: (key, value) => { try { if (value) localStorage.setItem(key, value); else localStorage.removeItem(key); } catch {} },
  };
  const fmtTime = (iso) => {
    const date = new Date(iso);
    if (Number.isNaN(date.getTime())) return '';
    return date.toLocaleString('ko-KR', { month: 'numeric', day: 'numeric', hour: '2-digit', minute: '2-digit', hourCycle: 'h23' });
  };
  const fit = (ta) => {
    ta.style.height = 'auto';
    ta.style.height = `${ta.scrollHeight + ta.offsetHeight - ta.clientHeight}px`;
  };
  const failText = (error) => (error?.code === 'quota_exceeded'
    ? '저장 공간이 가득 찼습니다. 해결된 코멘트를 지운 뒤 다시 저장해 주세요.'
    : `저장하지 못했습니다(${error?.code || '오류'}). 다시 눌러 주세요.`);

  /*__REPLIES__*/
  const chip = (c) => el('span', { class: `cc-chip ${turnOf(c)}`, text: TURN[turnOf(c)] });

  function toast(text, ms = 5000) {
    document.querySelector('.cc-toast')?.remove();
    const node = el('div', { class: 'cc-toast', role: 'status', text });
    document.body.append(node);
    setTimeout(() => node.remove(), ms);
  }

  // host: db(), comments(), canWrite(), repaint(), author?() -> {by, uid?}, nameOf?(entry), canEdit?(entry), canDelete?(entry), foldResolved?
  function create(host) {
    if (!document.getElementById('cc-style')) document.head.append(el('style', { id: 'cc-style', text: CSS }));
    let editing = null;
    let composer = null;
    let folded = new Set();
    try { folded = new Set(JSON.parse(store.get(FOLD_STORE) || '[]')); } catch {}
    const opened = new Set();
    const author = () => host.author?.() ?? { by: '나' };
    const nameOf = (entry, fallback) => host.nameOf?.(entry) ?? (entry.by || fallback);
    const canEdit = (entry) => host.canEdit?.(entry) ?? true;
    const canDelete = (entry) => host.canDelete?.(entry) ?? canEdit(entry);
    const collection = () => host.db().collection('comments');
    const latest = (c) => host.comments().find((x) => x.id === c.id) || c;

    const foldKey = (list) => list.map((c) => c.id).sort().join(',');
    const isFolded = (list) => {
      const key = foldKey(list);
      if (opened.has(key)) return false;
      return folded.has(key) || (host.foldResolved === true && list.every((c) => c.done));
    };
    const setFolded = (list, value) => {
      const key = foldKey(list);
      if (value) { folded.add(key); opened.delete(key); } else { folded.delete(key); opened.add(key); }
      store.set(FOLD_STORE, JSON.stringify([...folded]));
    };

    async function write(action, failed) {
      try { await action(); } catch (error) { toast(`${failed}(${error?.code || '오류'}).`); }
    }
    const remove = (c) => write(() => collection().doc(c.id).delete(), '코멘트를 지우지 못했습니다');
    const removeReply = (c, r) => write(() => collection().doc(c.id).update(replyPatch(latest(c), r, null)), '답글을 지우지 못했습니다');
    const toggleDone = (c) => write(
      () => collection().doc(c.id).update(c.done ? { done: false } : { done: true, doneAt: new Date().toISOString() }),
      '상태를 바꾸지 못했습니다',
    );

    function iconButton(name, label, onclick) {
      return el('button', { class: 'cc-icon', type: 'button', 'aria-label': label, title: label, onclick }, icon(name));
    }
    function deleteButton(label, onDelete) {
      const setLabel = (text) => { button.setAttribute('aria-label', text); button.title = text; };
      const button = iconButton('trash', label, () => {
        if (button.dataset.arm) { onDelete(); return; }
        button.dataset.arm = '1';
        button.classList.add('armed');
        setLabel('한 번 더 눌러 삭제');
        toast('한 번 더 누르면 삭제합니다.', 3000);
        setTimeout(() => { delete button.dataset.arm; button.classList.remove('armed'); setLabel(label); }, 3000);
      });
      return button;
    }
    function entryTools(entry, kind, onEdit, onDelete) {
      return [
        canEdit(entry) ? iconButton('pen', `${kind} 수정`, onEdit) : null,
        canDelete(entry) ? deleteButton(`${kind} 삭제`, onDelete) : null,
      ];
    }
    function head(entry, fallback, chipNode = null, tools = []) {
      const when = `${fmtTime(entry.at)}${entry.editedAt ? ' · 수정됨' : ''}`;
      return el('div', { class: 'cc-head' }, el('span', { class: 'cc-who', text: nameOf(entry, fallback) }), el('span', { class: 'cc-when', text: when }), el('span', { class: 'cc-gap' }), chipNode, tools.some(Boolean) ? el('div', { class: 'cc-tools' }, tools) : null);
    }

    function replies(c, { onEdit, slot } = {}) {
      return c.replies.map((r) => {
        const kind = (r.by || 'Claude') === 'Claude' ? ' claude' : '';
        if (slot && slot.id === replyId(r)) return el('div', { class: `cc-reply${kind}` }, head(r, 'Claude'), ...slot.nodes);
        const tools = onEdit ? entryTools(r, '답글', () => onEdit(r), () => removeReply(c, r)) : [];
        return el('div', { class: `cc-reply${kind}` }, head(r, 'Claude', null, tools), el('div', { class: 'cc-body', text: r.body }));
      });
    }

    /*__EDITOR__*/

    function itemView(c, view) {
      const writable = host.canWrite();
      const orig = view.orig?.(c);
      let node;
      // iOS 는 누른 동작 안에서 바로 focus 해야 키보드를 띄운다.
      const edit = (next) => {
        editing = { id: c.id, ...next };
        const editor = itemEditor(c, view);
        node.replaceWith(editor.node);
        editor.focus();
        editor.node.scrollIntoView({ block: 'nearest' });
      };
      const tools = writable ? entryTools(c, '코멘트', () => edit({ mode: 'edit', draft: c.body }), () => remove(c)) : [];
      node = el('div', { class: `cc-item${c.done ? ' done' : ''}`, 'data-id': c.id },
        head(c, '나', chip(c), [...tools, view.foldButton?.()]),
        orig ? el('div', { class: `cc-orig${orig.code ? ' code' : ''}` }, orig.label, el('q', { text: orig.text || ' ' })) : null,
        el('div', { class: 'cc-body', text: c.body }),
        ...replies(c, writable ? { onEdit: (r) => edit({ mode: 'reply-edit', reply: replyId(r), draft: r.body }) } : {}),
        writable ? el('div', { class: 'cc-acts' },
          el('button', { class: 'cc-btn', type: 'button', onclick: () => edit({ mode: 'reply', draft: '' }) }, '답글'),
          el('button', { class: 'cc-btn', type: 'button', onclick: () => toggleDone(c) }, c.done ? '다시 열기' : '해결')) : null);
      return node;
    }

    // title: 스레드 위 설명, orig(c): {label, text, code?} 원래 내용, onFold: 있으면 첫 항목에 접기 단추
    function thread(list, { title, orig, onFold } = {}) {
      const box = el('div', { class: 'cc cc-thread', onclick: (e) => e.stopPropagation(), onkeydown: (e) => e.stopPropagation() });
      if (title) box.append(el('div', { class: 'cc-title', text: title }));
      [...list].sort((a, b) => String(a.at).localeCompare(String(b.at))).forEach((c, i) => {
        const foldButton = onFold && i === 0
          ? () => el('button', { class: 'cc-icon', type: 'button', 'aria-label': '코멘트 접기', title: '접기', onclick: onFold }, icon('fold'))
          : null;
        const view = { orig, foldButton };
        if (editing?.id !== c.id) { box.append(itemView(c, view)); return; }
        const editor = itemEditor(c, view);
        box.append(editor.node);
        setTimeout(editor.focus);
      });
      return box;
    }

    function badge(list, onOpen) {
      const open = list.filter((c) => !c.done).length;
      return el('button', { type: 'button', class: `cc-badge ${open ? 'open' : 'done'}`, 'aria-label': `${open ? '열린' : '해결된'} 코멘트 ${open || list.length}개 펼치기`,
        onclick: (e) => { e.stopPropagation(); onOpen(); } }, icon(open ? 'bubble' : 'check', 13), String(open || list.length));
    }

    /*__COMPOSER__*/

    return { thread, badge, replies, compose, closeComposer, isFolded, setFolded };
  }

  return { create, normalize, turnOf, chip, icon, el, toast, fmtTime, CAN_HOVER };
})();
