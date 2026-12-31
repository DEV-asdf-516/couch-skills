// 책갈피: 파일마다 직접 꽂은 pin 과 스크롤로 저절로 남는 auto 를 marks/all 한 문서에 둔다.
// 다시 올리면 줄 번호가 밀리므로 줄 내용(code)을 함께 두고, 같은 번호의 내용이 다르면 내용이 같은 가장 가까운 줄로 옮겨 본다.
function resolveMark(f, m) {
  if (!m?.key) return null;
  const at = linePosition(f, m.key);
  if (at && f.hunks[at.hi].lines[at.i][3] === m.code) return { ...at, key: m.key };
  const want = Number(m.key.slice(1));
  let near = null;
  if (m.code?.trim()) f.hunks.forEach((h, hi) => h.lines.forEach(([t, o, n, s], i) => {
    if (s !== m.code || (t === '-' ? 'o' : 'n') !== m.key[0]) return;
    const line = t === '-' ? o : n;
    const d = Math.abs(line - want);
    if (!near || d < near.d) near = { key: lineKey(m.key[0], line), hi, i, d };
  }));
  return near || (at ? { ...at, key: m.key } : null);
}
function paintMarks(f) {
  document.querySelectorAll('#diff .ln.pin, #diff .ln.readmark').forEach((r) => r.classList.remove('pin', 'readmark'));
  const m = state.marks[f.id];
  const pin = resolveMark(f, m?.pin);
  const auto = resolveMark(f, m?.auto);
  fileView.pin = pin?.key;
  fileView.auto = auto?.key;
  if (pin) document.getElementById(`${f.id}-${pin.key}`)?.classList.add('pin');
  if (auto) document.getElementById(`${f.id}-${auto.key}`)?.classList.add('readmark');
  const btn = $('#pin-btn');
  if (btn) btn.hidden = !pin;
}
function goToMark(f, only) {
  const m = state.marks[f.id];
  const at = resolveMark(f, m?.pin) || (!only && resolveMark(f, m?.auto));
  if (!at) return false;
  const row = revealLine(at.key, true);
  if (!row) return false;
  scrollToRow(row, 'start');
  return true;
}
async function saveMark(f, kind, value) {
  if (!state.db || state.readOnly) return;
  if (!state.marksLoaded) { flashNote('책갈피를 아직 불러오는 중입니다. 잠시 뒤 다시 해 주세요.'); return; }
  state.marks = { ...state.marks, [f.id]: { ...state.marks[f.id], [kind]: value } };
  paintMarks(f);
  const files = markPatch?.files || {};
  markPatch = { files: { ...files, [f.id]: { ...files[f.id], [kind]: value } } };
  flushMarks();
}
// marks/all 은 한 번에 하나만 쓰고, 쓰는 동안 쌓인 변경은 다음 쓰기 하나로 합친다.
// unavailable 은 일시 장애라 잠깐 쉬고 한 번 더 쓴다. 스크롤로 남는 auto 만 실패하면 알리지 않는다.
let markPatch = null;
let markWriting = false;
async function flushMarks() {
  if (markWriting || !markPatch) return;
  markWriting = true;
  const patch = markPatch;
  markPatch = null;
  const ref = state.db.doc(MARKS_DOC);
  const write = async () => {
    if (state.marksExist) await ref.update(patch);
    else await ref.set(patch);
    state.marksExist = true;
  };
  try {
    await write();
  } catch (e) {
    try {
      if (e?.code !== 'unavailable') throw e;
      await new Promise((r) => setTimeout(r, 400 + Math.random() * 800));
      await write();
    } catch (e2) {
      if (Object.values(patch.files).some((m) => 'pin' in m)) flashNote(`책갈피를 저장하지 못했습니다(${e2?.code || '오류'}).`);
    }
  }
  markWriting = false;
  flushMarks();
}
// 파일을 열 때의 이동도 스크롤 이벤트를 내므로, 사용자가 직접 움직인 뒤부터만 읽은 자리로 기록한다.
let markTimer = 0;
for (const type of ['wheel', 'touchstart', 'keydown', 'mousedown']) window.addEventListener(type, () => { state.markArmed = true; }, { passive: true });
window.addEventListener('scroll', () => {
  if (state.onIndex || !state.markArmed) return;
  clearTimeout(markTimer);
  markTimer = setTimeout(() => {
    const f = currentFile();
    if (!f) return;
    const row = firstVisibleRow();
    const prev = state.marks[f.id]?.auto;
    if (!row || (prev?.key === row.dataset.key && prev?.code === row.dataset.code)) return;
    saveMark(f, 'auto', { key: row.dataset.key, code: row.dataset.code, at: new Date().toISOString() });
  }, 1200);
}, { passive: true });
