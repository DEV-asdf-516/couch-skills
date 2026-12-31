const DATA = JSON.parse(document.getElementById('diff-data').textContent);
const FILES = DATA.files;
const BY_ID = new Map(FILES.map((f, i) => [f.id, i]));
const BY_PATH = new Map(FILES.map((f) => [f.path, f]));
// 변경은 없지만 정의가 있어 참조 시트에서 열 수 있는 파일(읽기 전용, 목록·확인 집계에는 넣지 않는다).
const CONTEXT = DATA.context ?? [];
const CTX_BY_ID = new Map(CONTEXT.map((f) => [f.id, f]));
for (const f of CONTEXT) BY_PATH.set(f.path, f);
const fileById = (id) => (BY_ID.has(id) ? FILES[BY_ID.get(id)] : CTX_BY_ID.get(id));
const LANG = { ts: 'typescript', mts: 'typescript', js: 'javascript', mjs: 'javascript', cjs: 'javascript', json: 'json', md: 'markdown', yml: 'yaml', yaml: 'yaml', sh: 'bash', css: 'css', html: 'xml', java: 'java', kt: 'kotlin', kts: 'kotlin', sql: 'sql', xml: 'xml', properties: 'ini', toml: 'ini', ini: 'ini', py: 'python', go: 'go', rs: 'rust', diff: 'diff' };

const state = { comments: [], reviewed: new Set(), stale: new Set(), db: null, dbNote: '', readOnly: false, wrap: true, full: true, del: true, onIndex: true, indexY: 0, bulk: false, undo: null, theme: 'auto', checksExist: false, collapsed: new Set(), ranges: [], cmtTab: 'all', cmtOpen: new Set(), batchOpen: new Map() };
const CHECKS_DOC = 'checks/all';
const MARKS_DOC = 'marks/all';
// 터치 기기는 hover 가 없어 줄을 누르면 코멘트 입력칸이 함께 열리므로, 줄 번호를 누를 때만 책갈피 아이콘을 띄운다.
const NO_HOVER = window.matchMedia('(hover: none)');
const BOOKMARK_ICON = '<svg viewBox="0 0 24 24" width="13" height="13" aria-hidden="true"><path d="M6 3h12v18l-6-4.5L6 21z" fill="var(--bm-fill, none)" stroke="currentColor" stroke-width="2" stroke-linejoin="round"/></svg>';
Object.assign(state, { marks: {}, marksExist: false, marksLoaded: false, markArmed: false });
try { state.wrap = localStorage.getItem('wrap') !== '0'; state.full = localStorage.getItem('mode') !== 'changes'; state.del = localStorage.getItem('del') !== '0'; state.split = localStorage.getItem('split') === '1'; state.theme = localStorage.getItem('theme') || 'auto'; } catch {}
const THEME_LABEL = { auto: '자동', light: '라이트', dark: '다크' };
const THEME_NEXT = { auto: 'light', light: 'dark', dark: 'auto' };
const applyTheme = () => {
  if (state.theme === 'auto') delete document.documentElement.dataset.theme;
  else document.documentElement.dataset.theme = state.theme;
};
applyTheme();
const FOLD_CONTEXT = 4;
state.search = { open: false, q: '', matches: [], idx: -1 };
let searchTimer = 0;
state.gq = '';
let gsearchTimer = 0;
const GSEARCH_LIMIT = 500;

const $ = (sel, root = document) => root.querySelector(sel);
const { el, fmtTime } = CouchComments;
const comments = CouchComments.create({
  db: () => state.db,
  comments: () => state.comments,
  canWrite: () => Boolean(state.db) && !state.readOnly,
  repaint: () => rerenderKeepingPlace(),
});
const esc = (s) => s.replace(/[&<>]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;' }[c]));
const ext = (p) => (p.match(/\.([a-z0-9]+)$/i) || [])[1]?.toLowerCase();
// hljs 는 키워드를 한 종류로만 표시해서, VS Code 처럼 흐름 제어 키워드만 따로 칠한다.
const CONTROL_KEYWORD = /<span class="hljs-keyword">(if|else|return|export|import|from|for|while|do|switch|case|default|break|continue|throw|try|catch|finally|await|yield|as)<\/span>/g;
const recentHighlights = new Map();
function highlight(s, lang) {
  if (!s || !lang || !window.hljs) return esc(s);
  const key = lang + '\n' + s;
  if (recentHighlights.has(key)) return recentHighlights.get(key);
  try {
    const html = hljs.highlight(s, { language: lang, ignoreIllegals: true }).value.replace(CONTROL_KEYWORD, '<span class="hljs-keyword ctl">$1</span>');
    if (s.length < 2048) {
      if (recentHighlights.size >= 1024) recentHighlights.delete(recentHighlights.keys().next().value);
      recentHighlights.set(key, html);
    }
    return html;
  } catch { return esc(s); }
}
const splitPath = (p) => { const i = p.lastIndexOf('/'); return i < 0 ? ['', p] : [p.slice(0, i + 1), p.slice(i + 1)]; };
const lineKey = (side, line) => side + line;
const keyOf = ([t, o, n]) => t === '-' ? 'o' + o : 'n' + n;
// 실제 줄 좌표는 접기·좌우 보기나 DOM의 표시 범위와 무관하다.
const positions = new WeakMap();
function linePosition(f, key) {
  if (!positions.has(f)) {
    const index = new Map();
    f.hunks.forEach((h, hi) => h.lines.forEach((line, i) => index.set(keyOf(line), { hi, i })));
    positions.set(f, index);
  }
  return positions.get(f).get(key);
}

function parseHash() {
  const m = location.hash.match(/^#(f[0-9a-f]{8})(?:-([no])(\d+))?$/);
  if (!m || (!BY_ID.has(m[1]) && !CTX_BY_ID.has(m[1]))) return { view: 'index' };
  return { view: 'file', fid: m[1], side: m[2], line: m[3] ? Number(m[3]) : null };
}

function render() {
  const route = parseHash();
  state.onIndex = route.view === 'index';
  if (route.view === 'file') { renderFile(route); return; }
  clearTimeout(searchTimer);
  clearTimeout(markTimer);
  fileView = null;
  comments.closeComposer();
  renderIndex();
  window.scrollTo(0, state.indexY);
}
