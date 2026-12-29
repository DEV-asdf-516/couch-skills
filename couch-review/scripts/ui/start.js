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
  const db = await window.claude?.use?.('db');
  if (!db) {
    state.dbNote = '코멘트 저장소를 쓸 수 없는 화면입니다. diff 는 읽을 수 있지만 코멘트와 확인 표시는 저장되지 않습니다.';
    rerenderKeepingPlace();
    return;
  }
  state.db = db;
  let pending = 2;
  const timer = setTimeout(() => { state.dbNote = '코멘트를 아직 불러오지 못했습니다. 연결되면 자동으로 나타납니다.'; rerenderKeepingPlace(); }, 10000);
  const settle = (snap) => {
    if (!snap.metadata.fromCache && --pending <= 0) { clearTimeout(timer); if (state.dbNote.startsWith('코멘트를 아직')) state.dbNote = ''; }
  };
  const fail = (e) => { clearTimeout(timer); state.dbNote = `코멘트 저장소 연결이 끊겼습니다(${e.code}). 페이지를 다시 열어 주세요.`; rerenderKeepingPlace(); };
  db.collection('comments').onSnapshot((snap) => {
    state.comments = snap.docs.map((d) => CouchComments.normalize({ id: d.id, ...d.data() }));
    settle(snap);
    rerenderKeepingPlace();
  }, fail);
  db.doc(CHECKS_DOC).onSnapshot((snap) => {
    state.checksExist = snap.exists;
    const checks = (snap.exists && snap.data().files) || {};
    const marked = FILES.filter((f) => checks[f.id]);
    state.reviewed = new Set(marked.filter((f) => checks[f.id].hash === f.hash).map((f) => f.id));
    state.stale = new Set(marked.filter((f) => !state.reviewed.has(f.id)).map((f) => f.id));
    settle(snap);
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
