    function textForm({ value, label, placeholder, saveLabel, onInput, onCancel, onSave }) {
      const ta = el('textarea', { 'aria-label': label, placeholder });
      ta.value = value;
      const err = el('div', { class: 'cc-err', role: 'alert', hidden: true });
      const save = el('button', { class: 'cc-btn primary', type: 'button' }, saveLabel);
      const cancel = el('button', { class: 'cc-btn', type: 'button', onclick: onCancel }, '취소');
      ta.addEventListener('input', () => { fit(ta); onInput(ta.value); });
      ta.addEventListener('keydown', (e) => {
        // 한글 조합 중 Enter 는 조합 확정이다.
        if (e.isComposing) return;
        if (e.key === 'Enter' && (e.shiftKey || e.metaKey || e.ctrlKey)) { e.preventDefault(); save.click(); }
        else if (e.key === 'Escape' && !ta.value.trim()) onCancel();
      });
      save.addEventListener('click', async () => {
        const body = ta.value.trim();
        if (!body) { ta.focus(); return; }
        save.disabled = true;
        save.textContent = '저장 중';
        const error = await onSave(body);
        if (!error) return;
        err.hidden = false;
        err.textContent = failText(error);
        save.disabled = false;
        save.textContent = saveLabel;
      });
      const focus = () => { fit(ta); ta.focus(); ta.setSelectionRange(ta.value.length, ta.value.length); };
      return { ta, focus, nodes: [ta, err, el('div', { class: 'cc-acts end' }, el('span', { class: 'cc-hint' }, el('kbd', { text: 'Shift + Enter' }), el('span', { text: '저장' })), cancel, save)] };
    }

    function itemEditor(c, view) {
      const { mode, reply } = editing;
      const target = mode === 'reply-edit' ? c.replies.find((r) => replyId(r) === reply) : null;
      const before = mode === 'edit' ? c.body : target?.body;
      let node;
      const close = (next) => { editing = null; node.replaceWith(itemView(next, view)); };
      const form = textForm({
        value: editing.draft,
        label: mode === 'reply' ? '답글' : mode === 'edit' ? '코멘트 수정' : '답글 수정',
        placeholder: mode === 'reply' && c.done ? '답글을 달면 다시 열립니다.' : null,
        saveLabel: mode === 'reply' ? '답글 달기' : '저장',
        onInput: (draft) => { if (editing?.id === c.id) editing.draft = draft; },
        onCancel: () => close(c),
        onSave: async (body) => {
          if (body === before) { close(c); return null; }
          // 쓰기 직후 스냅샷이 스레드를 다시 그릴 때 같은 글이 담긴 편집기가 되살아나지 않도록 먼저 편집을 끝낸다.
          const saved = editing;
          editing = null;
          const now = new Date().toISOString();
          const current = latest(c);
          const patch = mode === 'reply'
            ? { replyMap: { [newReplyKey()]: { ...author(), body, at: now } }, done: false }
            : mode === 'edit' ? { body, editedAt: now } : replyPatch(current, target, { body, editedAt: now });
          try {
            await collection().doc(c.id).update(patch);
            if (node.isConnected) node.replaceWith(itemView(withPatch(current, patch), view));
            return null;
          } catch (error) {
            editing = { ...saved, draft: body };
            if (!node.isConnected) { toast(failText(error)); host.repaint(); }
            return error;
          }
        },
      });
      const bodyEl = el('div', { class: 'cc-body', text: c.body });
      const kids = mode === 'reply'
        ? [head(c, '나', chip(c)), bodyEl, ...replies(c), ...form.nodes]
        : mode === 'edit'
          ? [head(c, '나', chip(c)), ...form.nodes, ...replies(c)]
          : [head(c, '나', chip(c)), bodyEl, ...replies(c, { slot: { id: reply, nodes: form.nodes } })];
      node = el('div', { class: 'cc-item editing' }, ...kids);
      return { node, focus: form.focus };
    }
