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
  const ids = [...readIds(f)].filter(([key]) => !hidesDel(f) || key[0] === 'n').map(([, id]) => id);
  const count = ids.filter((id) => read.has(id)).length;
  return count ? `확인 ${count}/${ids.length}` : '확인';
}
function paintReads(f) {
  const diff = $('#diff');
  if (!diff) return;
  diff.classList.toggle('can-read', canRead());
  const ids = readIds(f);
  const read = readSet(f);
  // 빈 줄은 바로 위 바뀐 줄을 따라 흐려져 읽은 묶음이 끊겨 보이지 않게 한다.
  const above = { add: false, del: false };
  for (const row of diff.querySelectorAll('.ln')) {
    const kind = row.classList.contains('add') ? 'add' : row.classList.contains('del') ? 'del' : null;
    if (!kind) { above.add = false; above.del = false; continue; }
    const id = ids.get(row.dataset.key);
    if (id) above[kind] = read.has(id);
    row.classList.toggle('read', above[kind]);
    row.querySelector('.rd')?.setAttribute('aria-pressed', String(above[kind]));
  }
  const btn = $('#rv-btn');
  if (btn) btn.textContent = reviewLabel(f);
}
function readButton(f, key, row) {
  const btn = el('button', {
    class: 'rd', type: 'button', 'aria-label': '읽음', 'aria-pressed': 'false',
    onkeydown: (e) => e.stopPropagation(),
    onclick: (e) => {
      e.stopPropagation();
      const on = !row.classList.contains('read');
      setRead(f, readIds(f).get(key), on);
      if (!NO_HOVER.matches) return;
      hideLineButtons();
      if (on) nextUnread(row)?.classList.add('rd-show');
    },
  });
  btn.innerHTML = CHECK_ICON;
  return btn;
}
function hideLineButtons(except) {
  document.querySelectorAll('#diff .ln.bm-show, #diff .ln.rd-show').forEach((r) => {
    r.classList.remove('rd-show');
    if (r !== except) r.classList.remove('bm-show');
  });
}
// 터치에서는 ✓ 를 누르면 같은 변경 묶음의 다음 안 읽은 줄로 ✓ 가 옮겨 가 한 번씩 눌러 내려간다.
function nextUnread(row) {
  const oneSide = row.parentElement.classList.contains('split');
  const kind = row.classList.contains('add') ? 'add' : 'del';
  for (let r = row.nextElementSibling; r; r = r.nextElementSibling) {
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
function setRead(f, id, on) {
  if (!canRead()) return;
  const next = new Set(readSet(f));
  if (on) next.add(id); else next.delete(id);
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
