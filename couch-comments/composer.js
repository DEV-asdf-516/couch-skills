    function closeComposer() {
      composer?.node.remove();
      composer = null;
    }
    // data: 코멘트 문서에 함께 저장할 위치 정보, place(node): 입력창을 화면에 넣는 함수
    function compose({ key, title, data, place }) {
      if (composer && !composer.node.isConnected) composer = null;
      if (composer) {
        const same = composer.key === key;
        if (composer.form.ta.value.trim() && !same) {
          composer.node.scrollIntoView({ block: 'center' });
          composer.form.ta.focus();
          toast('쓰던 코멘트가 있습니다. 저장하거나 취소해 주세요.');
          return;
        }
        closeComposer();
        if (same) return;
      }
      if (!host.db()) { toast('코멘트 저장소에 연결되지 않아 지금은 코멘트를 남길 수 없습니다.'); return; }
      if (!host.canWrite()) { toast('이 화면에서는 코멘트를 쓸 권한이 없습니다.'); return; }
      const draftKey = `cmtDraft:${location.pathname}:${key}`;
      const node = el('div', { class: 'cc cc-composer', onclick: (e) => e.stopPropagation(), onkeydown: (e) => e.stopPropagation() });
      const form = textForm({
        value: store.get(draftKey) || '',
        label: '코멘트',
        placeholder: '무엇을 바꾸면 좋을지 적어 주세요.',
        saveLabel: '저장',
        onInput: (draft) => store.set(draftKey, draft),
        onCancel: () => { store.set(draftKey, ''); closeComposer(); },
        onSave: async (body) => {
          try {
            await collection().add({ ...data, ...(author().uid ? { uid: author().uid } : {}), body, at: new Date().toISOString(), done: false });
            store.set(draftKey, '');
            if (composer?.node === node) closeComposer(); else node.remove();
            return null;
          } catch (error) { return error; }
        },
      });
      if (title) node.append(el('div', { class: 'cc-title', text: title }));
      node.append(...form.nodes);
      place(node);
      composer = { key, node, form };
      form.focus();
      node.scrollIntoView({ block: 'nearest' });
    }
