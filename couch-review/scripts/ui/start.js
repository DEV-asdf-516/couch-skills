// 파일을 그린 뒤의 스크롤은 목록 위치가 아니므로 목록을 보는 동안만 기록한다.
window.addEventListener('scroll', () => { if (state.onIndex) state.indexY = window.scrollY; }, { passive: true });
// 페이지가 프레임 안에서 열려 history.back() 이 듣지 않으므로, 해시 이동 기록을 직접 쌓아 "뒤로"에 쓴다.
const navStack = [];
let lastHash = location.hash;
let goingBack = false;
window.addEventListener('hashchange', () => {
  if (!goingBack) navStack.push(lastHash);
  goingBack = false;
  lastHash = location.hash;
});
function goBack() {
  const prev = navStack.pop() ?? '';
  if ((prev || '#') === (location.hash || '#')) { render(); return; }
  goingBack = true;
  location.hash = prev || '#';
}
window.addEventListener('hashchange', render);
render();

(async () => {
  let db;
  try {
    db = await window.claude?.use?.('db');
  } catch (error) {
    state.dbNote = error?.code === 'not_declared'
      ? '댓글 DB가 선언되지 않았습니다. 게시자에게 DB 연결을 요청하세요.'
      : '댓글 저장소에 연결하지 못했습니다. 새로고침 후 다시 시도하세요.';
    rerenderKeepingPlace();
    return;
  }
  if (!db) {
    state.dbNote = '코멘트 저장소를 쓸 수 없는 화면입니다. diff 는 읽을 수 있지만 코멘트와 확인 표시는 저장되지 않습니다.';
    rerenderKeepingPlace();
    return;
  }
  state.db = db;
  const pending = new Set(['comments', 'checks']);
  const timer = setTimeout(() => { state.dbNote = '코멘트를 아직 불러오지 못했습니다. 연결되면 자동으로 나타납니다.'; rerenderKeepingPlace(); }, 10000);
  const settle = (name, snap) => {
    if (snap.metadata?.fromCache) return;
    pending.delete(name);
    if (!pending.size) { clearTimeout(timer); if (state.dbNote.startsWith('코멘트를 아직')) state.dbNote = ''; }
  };
  const fail = (e) => { clearTimeout(timer); state.dbNote = `코멘트 저장소 연결이 끊겼습니다(${e.code}). 페이지를 다시 열어 주세요.`; rerenderKeepingPlace(); };
  db.collection('comments').onSnapshot((snap) => {
    state.comments = snap.docs.map((d) => CouchComments.normalize({ id: d.id, ...d.data() }));
    settle('comments', snap);
    rerenderKeepingPlace();
  }, fail);
  db.doc(CHECKS_DOC).onSnapshot((snap) => {
    state.checksExist = snap.exists;
    const checks = (snap.exists && snap.data().files) || {};
    const marked = FILES.filter((f) => checks[f.id]);
    state.reviewed = new Set(marked.filter((f) => checks[f.id].hash === f.hash).map((f) => f.id));
    state.stale = new Set(marked.filter((f) => !state.reviewed.has(f.id)).map((f) => f.id));
    settle('checks', snap);
    rerenderKeepingPlace();
  }, fail);
  db.doc(MARKS_DOC).onSnapshot((snap) => {
    state.marksExist = snap.exists;
    state.marks = (snap.exists && snap.data().files) || {};
    const first = !state.marksLoaded;
    state.marksLoaded = true;
    const f = currentFile();
    if (!f) return;
    if (first && !parseHash().line && !state.markArmed) goToMark(f);
    paintMarks(f);
  }, fail);
  db.collection('reads').onSnapshot(receiveReads, fail);
  rerenderKeepingPlace();
})();
