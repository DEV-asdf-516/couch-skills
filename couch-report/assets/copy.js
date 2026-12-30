(() => {
  const style = document.createElement('style');
  style.textContent = `pre { position: relative; } pre code { padding-right: 44px; min-height: 1.6em; }
.copy { position: absolute; top: 4px; right: 4px; display: grid; place-items: center; width: 28px; height: 28px; padding: 0; border: 1px solid var(--rule); border-radius: 6px; background: var(--bg); color: var(--ink); cursor: pointer; }
.copy svg { width: 16px; height: 16px; fill: none; stroke: currentColor; stroke-width: 2; stroke-linecap: round; stroke-linejoin: round; }
@media (hover: hover) { .copy { opacity: 0; } pre:hover .copy, .copy:focus-visible, .copy[data-shown] { opacity: 1; } }
@media print { .copy { display: none; } pre code { padding-right: 12px; } }`;
  document.head.append(style);

  const ICONS = {
    복사: '<rect x="9" y="9" width="12" height="12" rx="2"/><path d="M5 15H4a2 2 0 0 1-2-2V4a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v1"/>',
    복사됨: '<path d="M4 12l6 6L20 6"/>',
    '선택됨, 직접 복사': '<path d="M12 7v6M12 17h.01"/><circle cx="12" cy="12" r="10"/>',
  };
  function show(button, state) {
    button.innerHTML = `<svg viewBox="0 0 24 24" aria-hidden="true">${ICONS[state]}</svg>`;
    button.setAttribute('aria-label', state);
    button.title = state;
  }

  function copyBySelection(text) {
    const area = document.createElement('textarea');
    area.value = text;
    area.style.cssText = 'position:fixed;top:0;opacity:0';
    document.body.append(area);
    area.select();
    const copied = document.execCommand('copy');
    area.remove();
    return copied;
  }

  for (const pre of document.querySelectorAll('main pre')) {
    const code = pre.querySelector('code');
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'copy';
    show(button, '복사');
    button.addEventListener('click', async () => {
      const text = code.textContent;
      // 게시 페이지의 프레임이 클립보드 권한을 막으면 선택 복사로 넘어간다.
      const copied = await navigator.clipboard.writeText(text).then(() => true, () => copyBySelection(text));
      if (!copied) window.getSelection().selectAllChildren(code);
      show(button, copied ? '복사됨' : '선택됨, 직접 복사');
      button.dataset.shown = '';
      setTimeout(() => { show(button, '복사'); delete button.dataset.shown; }, 1500);
    });
    pre.append(button);
  }
})();
