const changeTop = () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--bar-h')) || 120;
// 문서 끝에서는 남은 변경을 바 아래까지 끌어올릴 수 없으므로 마지막 변경에 온 것으로 본다.
const atBottom = () => window.scrollY > 0 && window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 2;
// 화면 밖의 변경은 블록 위치만 비교하고 보이는 변경만 실제 줄의 위치를 읽는다.
function lineTop(key) {
  const b = Math.floor(fileView.byKey.get(key) / BLOCK_ROWS);
  const node = fileView.mounted.has(b)
    ? document.getElementById(`${fileView.f.id}-${key}`)
    : fileView.blocks[b];
  return node.getBoundingClientRect().top;
}
function firstVisibleRow() {
  const top = changeTop();
  const rows = document.querySelectorAll('#diff .ln:not([hidden])');
  return rows[lowerBound(rows, (r) => r.getBoundingClientRect().top >= top - 2)];
}
function scrollToRow(row, block = 'center') {
  fileView.anchor = row.closest('.diff-block');
  row.scrollIntoView({ block });
  scheduleViewport();
}
function jumpChange(dir) {
  const { changes } = fileView;
  if (!changes.length) return;
  const top = changeTop();
  const i = dir > 0
    ? atBottom() ? 0 : lowerBound(changes, (key) => lineTop(key) > top + 4)
    : lowerBound(changes, (key) => lineTop(key) >= top - 4) - 1;
  scrollToRow(mountLine(changes.at(i) ?? changes[0]), 'start');
}
function updateJump() {
  const count = $('#jump-count');
  if (!count || !fileView) return;
  const { changes } = fileView;
  const top = changeTop();
  const current = atBottom() ? changes.length : lowerBound(changes, (key) => lineTop(key) > top + 4);
  const label = changes.length ? `${current || '–'}/${changes.length}` : '변경 없음';
  if (count.textContent !== label) count.textContent = label;
}
let jumpFrame = 0;
function scheduleViewport() {
  if (jumpFrame || !fileView) return;
  jumpFrame = requestAnimationFrame(() => { jumpFrame = 0; fillViewport(); updateJump(); });
}
window.addEventListener('scroll', scheduleViewport, { passive: true });
window.addEventListener('resize', scheduleViewport);
new ResizeObserver(() => {
  if (fileView) { setBarHeight(); scheduleViewport(); }
}).observe($('#bar'));
