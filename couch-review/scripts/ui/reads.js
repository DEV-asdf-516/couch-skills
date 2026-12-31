// 읽은 줄: reads/<fid> 문서 하나에 그 파일의 읽은 줄 id 를 모두 둔다.
// 다시 올리면 줄 번호가 밀리므로 id 는 번호 대신 줄 내용과 같은 쪽 윗줄 내용으로 만든다. 줄이나 바로 윗줄이 바뀌면 안 읽은 줄이 된다.
const CHECK_ICON = '<svg viewBox="0 0 24 24" width="14" height="14" aria-hidden="true"><path d="M5 12.5l4.5 4.5L19 7.5" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" stroke-linejoin="round"/></svg>';
Object.assign(state, { reads: new Map(), readsStored: new Map(), readsLoaded: false });

function textHash(s) {
  let a = 0xdeadbeef;
  let b = 0x41c6ce57;
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    a = Math.imul(a ^ c, 2654435761);
    b = Math.imul(b ^ c, 1597334677);
  }
  a = Math.imul(a ^ (a >>> 16), 2246822507) ^ Math.imul(b ^ (b >>> 13), 3266489909);
  b = Math.imul(b ^ (b >>> 16), 2246822507) ^ Math.imul(a ^ (a >>> 13), 3266489909);
  return (4294967296 * (2097151 & b) + (a >>> 0)).toString(36);
}

const readIdCache = new Map();
// 바뀐 줄의 lineKey → 읽음 id. 빈 줄은 읽을 것이 없어 넣지 않는다.
function readIds(f) {
  if (readIdCache.has(f.id)) return readIdCache.get(f.id);
  const ids = new Map();
  const seen = new Map();
  for (const h of f.ctx ? [] : f.hunks) {
    const above = { o: '', n: '' };
    for (const [t, o, n, s] of h.lines) {
      if (!s.trim()) continue;
      if (t === ' ') { above.o = s; above.n = s; continue; }
      const side = t === '-' ? 'o' : 'n';
      const base = side + textHash(`${above[side]}\n${s}`);
      const nth = seen.get(base) ?? 0;
      seen.set(base, nth + 1);
      ids.set(lineKey(side, t === '-' ? o : n), `${base}.${nth}`);
      above[side] = s;
    }
  }
  readIdCache.set(f.id, ids);
  return ids;
}
const readSet = (f) => state.reads.get(f.id) ?? new Set();
const canRead = () => Boolean(state.db) && !state.readOnly && state.readsLoaded;

function reviewLabel(f) {
  if (state.reviewed.has(f.id)) return '✓ 확인함';
  const read = readSet(f);
  if (!read.size) return '확인';
  const hide = hidesDel(f);
  let total = 0;
  let count = 0;
  for (const [key, id] of readIds(f)) {
    if (hide && key[0] === 'o') continue;
    total++;
    if (read.has(id)) count++;
  }
  return count ? `확인 ${count}/${total}` : '확인';
}
function paintReads(f, block) {
  const diff = $('#diff');
  if (!diff || f.ctx) return;
  if (!block) diff.classList.toggle('can-read', canRead());
  const read = readSet(f);
  const ids = read.size ? readIds(f) : null;
  if (block && !read.size) return;
  // 빈 줄은 바로 위 바뀐 줄을 따라 흐려져 읽은 묶음이 끊겨 보이지 않게 한다.
  for (const row of (block ?? diff).querySelectorAll('.ln')) {
    const kind = row.classList.contains('add') ? 'add' : row.classList.contains('del') ? 'del' : null;
    const btn = row.querySelector('.rd');
    if (btn) {
      const span = rowSpan(f, row);
      btn.setAttribute('aria-pressed', String(Boolean(read.size) && allRead(f, spanKeys(f, span))));
      btn.setAttribute('aria-label', span.from === span.to ? '읽음' : '블록 읽음');
    }
    if (!kind) continue;
    let id = ids?.get(row.dataset.key);
    if (!id && read.size) {
      const { hi, i } = lineAt(row);
      const lines = f.hunks[hi].lines;
      for (let k = i - 1; k >= 0 && !id && lines[k][0] !== ' '; k--) {
        if (lines[k][0] === lines[i][0]) id = ids.get(keyOf(lines[k]));
      }
    }
    row.classList.toggle('read', read.has(id));
  }
  if (block) return;
  const btn = $('#rv-btn');
  if (btn) btn.textContent = reviewLabel(f);
}
// 접기 범위는 닫는 괄호 줄을 남기므로, 블록을 통째로 읽을 때는 그 줄까지 넣는다.
function blockEnd(lines, hi, i) {
  const indent = (s) => s.match(/^[ \t]*/)[0].replace(/\t/g, '  ').length;
  let end = state.ranges[hi].get(i);
  for (let k = end + 1; k < lines.length; k++) {
    const s = lines[k][3];
    if (!s.trim()) continue;
    if (!/^\s*[})\]][^{]*$/.test(s) || indent(s) !== indent(lines[i][3])) break;
    end = k;
  }
  return end;
}
const lineAt = (row) => ({ hi: Number(row.dataset.h), i: Number(row.dataset.i) });
const isBefore = (a, b) => a.hi < b.hi || (a.hi === b.hi && a.i < b.i);
// 바뀌지 않은 머리줄과 접힌 머리줄은 블록 전체를, 나머지는 그 줄 하나를 가리킨다.
function rowSpan(f, row) {
  const at = lineAt(row);
  const { lines } = f.hunks[at.hi];
  const block = state.ranges[at.hi].has(at.i) && (lines[at.i][0] === ' ' || row.classList.contains('folded'));
  return { from: at, to: block ? { hi: at.hi, i: blockEnd(lines, at.hi, at.i) } : at };
}
// 숨긴 지운 줄은 보지 않은 줄이라 넣지 않는다. mark 를 주면 그 쪽(+ 또는 -) 줄만 고른다.
function spanKeys(f, { from, to }, mark) {
  const keys = [];
  for (let hi = from.hi; hi <= to.hi; hi++) {
    const { lines } = f.hunks[hi];
    const last = hi === to.hi ? to.i : lines.length - 1;
    for (let i = hi === from.hi ? from.i : 0; i <= last; i++) {
      const [t, o, n] = lines[i];
      if (t === ' ' || (t === '-' && hidesDel(f)) || (mark && t !== mark)) continue;
      const key = lineKey(t === '-' ? 'o' : 'n', t === '-' ? o : n);
      if (lines[i][3].trim()) keys.push(key);
    }
  }
  return keys;
}
const allRead = (f, keys) => keys.length > 0 && keys.every((key) => readSet(f).has(readIds(f).get(key)));

const readTemplate = el('button', { class: 'rd', type: 'button', 'aria-label': '읽음', 'aria-pressed': 'false' });
readTemplate.innerHTML = CHECK_ICON;
function readButton(f, row) {
  const span = rowSpan(f, row);
  if (!spanKeys(f, span).length) return null;
  const btn = readTemplate.cloneNode(true);
  if (span.from !== span.to) btn.setAttribute('aria-label', '블록 읽음');
  return btn;
}
function applyRead(f, keys, on, lastRow) {
  setRead(f, keys.map((key) => readIds(f).get(key)), on);
  if (!NO_HOVER.matches) return;
  hideLineButtons();
  if (on && lastRow.matches('.add, .del')) nextUnread(lastRow)?.classList.add('rd-show');
}

// ✓ 를 누른 채 끌면 지나간 줄을 한 번에 처리한다. 첫 줄이 안 읽은 줄이면 모두 읽음, 읽은 줄이면 모두 해제한다.
let readDragged = false;
function startReadDrag(f, row, btn, down) {
  const startKeys = spanKeys(f, rowSpan(f, row));
  const on = !allRead(f, startKeys);
  const diff = $('#diff');
  // 좌우 보기에서는 시작한 칸만 칠한다.
  const mark = splits(f) && row.matches('.add, .del') ? (row.classList.contains('add') ? '+' : '-') : null;
  let y = down.clientY;
  let over = row;
  let keys = startKeys;
  let frame = 0;
  readDragged = false;
  btn.setPointerCapture(down.pointerId);
  const track = () => {
    const hit = document.elementFromPoint(down.clientX, y)?.closest('#diff .ln');
    if (!hit || hit === over) return;
    over = hit;
    readDragged = true;
    diff.classList.add('rd-dragging');
    row.classList.add('rd-from');
    const a = rowSpan(f, row);
    const b = rowSpan(f, over);
    keys = spanKeys(f, { from: isBefore(b.from, a.from) ? b.from : a.from, to: isBefore(a.to, b.to) ? b.to : a.to }, mark);
    const picked = new Set(keys);
    diff.querySelectorAll('.ln').forEach((r) => r.classList.toggle('rd-pick', picked.has(r.dataset.key)));
  };
  const scroll = () => {
    const top = changeTop() + 30;
    const bottom = window.innerHeight - 70;
    const by = y < top ? y - top : y > bottom ? y - bottom : 0;
    if (by && readDragged) { window.scrollBy(0, Math.max(-16, Math.min(16, by / 3))); track(); }
    frame = requestAnimationFrame(scroll);
  };
  const move = (e) => { y = e.clientY; track(); };
  const stop = (e) => {
    cancelAnimationFrame(frame);
    btn.removeEventListener('pointermove', move);
    btn.removeEventListener('pointerup', stop);
    btn.removeEventListener('pointercancel', stop);
    diff.classList.remove('rd-dragging');
    row.classList.remove('rd-from');
    diff.querySelectorAll('.rd-pick').forEach((r) => r.classList.remove('rd-pick'));
    if (!readDragged) return;
    if (e.type === 'pointerup') applyRead(f, keys, on, isBefore(lineAt(row), lineAt(over)) ? over : row);
    // 끌기를 끝낼 때 뒤따르는 click 이 첫 줄을 다시 뒤집지 않게 한다.
    setTimeout(() => { readDragged = false; });
  };
  btn.addEventListener('pointermove', move);
  btn.addEventListener('pointerup', stop);
  btn.addEventListener('pointercancel', stop);
  frame = requestAnimationFrame(scroll);
}
function hideLineButtons(except) {
  document.querySelectorAll('#diff .ln.bm-show, #diff .ln.rd-show').forEach((r) => {
    r.classList.remove('rd-show');
    if (r !== except) r.classList.remove('bm-show');
  });
}
// 터치에서는 ✓ 를 누르면 같은 변경 묶음의 다음 안 읽은 줄로 ✓ 가 옮겨 가 한 번씩 눌러 내려간다.
function nextUnread(row) {
  const oneSide = row.closest('.split');
  const kind = row.classList.contains('add') ? 'add' : 'del';
  const next = (r) => r.nextElementSibling || r.parentElement.nextElementSibling?.firstElementChild;
  for (let r = next(row); r; r = next(r)) {
    const cls = r.classList;
    if (cls.contains('hunk') || cls.contains('fold')) return null;
    if (!cls.contains('ln')) continue;
    if (!cls.contains('add') && !cls.contains('del')) return null;
    if (r.hidden || (oneSide && !cls.contains(kind))) continue;
    if (!cls.contains('read') && r.querySelector('.rd')) return r;
  }
  return null;
}

// 파일마다 한 번에 하나만 쓰고, 쓰는 동안 바뀐 파일은 마지막 상태로 다시 쓴다. 아직 못 쓴 파일은 늦게 온 스냅샷으로 덮지 않는다.
const readDirty = new Set();
let readSaving = null;
function setRead(f, ids, on) {
  if (!canRead()) return;
  const next = new Set(readSet(f));
  for (const id of ids) { if (on) next.add(id); else next.delete(id); }
  state.reads.set(f.id, next);
  readDirty.add(f.id);
  paintReads(f);
  flushReads();
}
function receiveReads(snap) {
  // 캐시 스냅샷은 다른 기기가 저장한 것보다 옛것일 수 있고, 문서를 통째로 쓰므로 서버 값을 받기 전에는 쓰지 않는다.
  if (!snap.metadata.fromCache) state.readsLoaded = true;
  state.readsStored = new Map(snap.docs.map((d) => [d.id, new Set(d.data().lines)]));
  const kept = [...state.reads].filter(([fid]) => readDirty.has(fid) || readSaving === fid);
  state.reads = new Map([...state.readsStored, ...kept]);
  const f = currentFile();
  if (f) paintReads(f);
}
async function flushReads() {
  if (readSaving) return;
  while (readDirty.size) {
    const [fid] = readDirty;
    readDirty.delete(fid);
    readSaving = fid;
    const f = fileById(fid);
    const live = new Set(readIds(f).values());
    const lines = [...readSet(f)].filter((id) => live.has(id));
    const write = () => state.db.doc(`reads/${fid}`).set({ path: f.path, lines });
    try {
      try { await write(); } catch (e) {
        if (e?.code !== 'unavailable') throw e;
        await new Promise((r) => setTimeout(r, 400 + Math.random() * 800));
        await write();
      }
      state.readsStored.set(fid, new Set(lines));
    } catch (e) {
      readDirty.delete(fid);
      state.reads.set(fid, state.readsStored.get(fid) ?? new Set());
      if (e?.code === 'invalid_argument') state.readOnly = true;
      flashNote(state.readOnly ? '이 화면에서는 기록할 권한이 없어 읽기만 됩니다.' : `읽은 줄을 저장하지 못했습니다(${e?.code || '오류'}).`);
    }
    readSaving = null;
  }
}
