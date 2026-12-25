const changeTop = () => parseFloat(getComputedStyle(document.documentElement).getPropertyValue('--bar-h')) || 120;
// 문서 끝에서는 남은 변경을 바 아래까지 끌어올릴 수 없으므로 마지막 변경에 온 것으로 본다.
const atBottom = () => window.scrollY > 0 && window.scrollY + window.innerHeight >= document.documentElement.scrollHeight - 2;
function jumpChange(dir) {
  const marks = [...document.querySelectorAll('#diff .ln.chg:not([hidden])')];
  const top = changeTop();
  const target = dir > 0
    ? !atBottom() && marks.find((m) => m.getBoundingClientRect().top > top + 4)
    : marks.filter((m) => m.getBoundingClientRect().top < top - 4).pop();
  (target || marks.at(dir > 0 ? 0 : -1))?.scrollIntoView({ block: 'start' });
}
function updateJump() {
  const count = $('#jump-count');
  if (!count) return;
  const marks = [...document.querySelectorAll('#diff .ln.chg:not([hidden])')];
  const top = changeTop();
  let current = 0;
  marks.forEach((m, i) => { if (m.getBoundingClientRect().top <= top + 4) current = i + 1; });
  if (atBottom()) current = marks.length;
  count.textContent = marks.length ? `${current || '–'}/${marks.length}` : '변경 없음';
}
let jumpFrame = 0;
window.addEventListener('scroll', () => {
  if (jumpFrame) return;
  jumpFrame = requestAnimationFrame(() => { jumpFrame = 0; updateJump(); });
}, { passive: true });
