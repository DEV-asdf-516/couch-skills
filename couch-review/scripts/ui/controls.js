function paintNote() {
  const note = $('#main > .note');
  if (!state.dbNote) { note?.remove(); return; }
  const node = note || el('div');
  node.className = state.readOnly ? 'note warn' : 'note';
  if (node.textContent !== state.dbNote) node.textContent = state.dbNote;
  if (!note) $('#main').prepend(node);
}
function flashNote(text) {
  state.dbNote = text;
  render();
}

// db 에 일괄 쓰기가 없어 파일마다 문서를 두면 섹션 일괄 처리가 한 건씩 느리게 저장된다.
// 그래서 확인 표시는 문서 하나(checks/all)의 files 맵에 두고, update 가 중첩 객체를 병합하는 것으로 한 번에 쓴다.
async function setReviewed(files, done) {
  const at = new Date().toISOString();
  const patch = Object.fromEntries(files.map((f) => [f.id, done ? { path: f.path, hash: f.hash, at } : null]));
  const ref = state.db.doc(CHECKS_DOC);
  try {
    if (state.checksExist) await ref.update({ files: patch });
    else await ref.set({ files: patch });
  } catch (e) {
    if (e?.code === 'invalid_argument') { state.readOnly = true; state.dbNote = '이 화면에서는 기록할 권한이 없어 읽기만 됩니다.'; }
    else state.dbNote = `확인 표시를 저장하지 못했습니다(${e?.code || '오류'}).`;
    render();
  }
}
// 되돌리기는 마지막 일괄 처리 하나만 기억한다. 그 뒤 파일 하나를 직접 바꾸면 그 선택을 덮어쓰지 않도록 버린다.
function toggleReviewed(f) {
  state.undo = null;
  return setReviewed([f], !state.reviewed.has(f.id));
}
async function writeBulk(files, done) {
  state.bulk = true;
  rerenderKeepingPlace();
  await setReviewed(files, done);
  state.bulk = false;
  rerenderKeepingPlace();
}
function toggleGroup(name, files) {
  const unchecked = files.filter((f) => !state.reviewed.has(f.id));
  const changed = unchecked.length ? unchecked : files;
  state.undo = { name, files: changed, done: !unchecked.length };
  return writeBulk(changed, unchecked.length > 0);
}
function undoGroup() {
  const { files, done } = state.undo;
  state.undo = null;
  return writeBulk(files, done);
}
function toggleWrap() {
  state.wrap = !state.wrap;
  try { localStorage.setItem('wrap', state.wrap ? '1' : '0'); } catch {}
  rerenderAtSameLine();
}
const canSplit = (f) => f.status === 'M' && !f.binary;
const splits = (f) => state.split && canSplit(f);
// 좌우 보기에서 지운 줄 바로 뒤는 같은 줄의 오른쪽 칸이라, 줄 아래에 끼우는 코멘트와 입력칸은 그 뒤에 둔다.
const rowEnd = (row) => (row.classList.contains('del') && row.closest('.split') ? row.nextElementSibling : row);
const hidesDel = (f) => !state.del && f.status !== 'D' && !splits(f);
function toggleSplit() {
  state.split = !state.split;
  try { localStorage.setItem('split', state.split ? '1' : '0'); } catch {}
  rerenderAtSameLine();
}
function toggleDel() {
  state.del = !state.del;
  try { localStorage.setItem('del', state.del ? '1' : '0'); } catch {}
  rerenderAtSameLine();
}
function themeButton() { return el('button', { class: 'btn', type: 'button', onclick: cycleTheme, title: '자동은 기기 설정을 따릅니다' }, `테마: ${THEME_LABEL[state.theme] || THEME_LABEL.auto}`); }
function cycleTheme(e) {
  state.theme = THEME_NEXT[state.theme] || 'light';
  try { localStorage.setItem('theme', state.theme); } catch {}
  applyTheme();
  e.currentTarget.textContent = `테마: ${THEME_LABEL[state.theme]}`;
}
function toggleFull() {
  state.full = !state.full;
  try { localStorage.setItem('mode', state.full ? 'full' : 'changes'); } catch {}
  rerenderAtSameLine();
}
function rerenderAtSameLine() {
  const anchor = firstVisibleRow();
  const route = parseHash();
  if (route.view !== 'file') { render(); return; }
  renderFile({ ...route, line: null, anchor: anchor && { ...lineAt(anchor), key: anchor.dataset.key, top: anchor.getBoundingClientRect().top } });
}
function nearestRow(hi, i) {
  let prev;
  for (const row of fileView.rows) {
    const cell = row.pair?.find((r) => r && !r.hidden) ?? row;
    if (!cell.key || cell.hidden) continue;
    if (cell.hi > hi || (cell.hi === hi && cell.i >= i)) return mountLine(cell.key);
    prev = cell;
  }
  return prev && mountLine(prev.key);
}

function rerenderKeepingPlace() {
  const route = parseHash();
  if (route.view === 'file') {
    const f = fileById(route.fid);
    if (fileView?.f !== f) return;
    paintNote();
    refreshThreads(f);
    paintReads(f);
    if (!state.markArmed && fileView.flash) {
      const target = document.getElementById(`${f.id}-${fileView.flash}`);
      if (target) scrollToRow(target);
    }
    scheduleViewport();
    const btn = $('#rv-btn');
    const done = state.reviewed.has(f.id);
    if (btn) { btn.classList.toggle('on', done); btn.disabled = !state.db || state.readOnly; }
    $('#bar .progress').replaceWith(progressBar());
  } else {
    const y = window.scrollY;
    renderIndex();
    window.scrollTo(0, y);
  }
}
