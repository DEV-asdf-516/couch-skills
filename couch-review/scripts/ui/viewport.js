// DOM에는 화면 주변 블록만 둔다. 검색·링크·변경 이동은 화면 밖까지 포함한 줄 순서를 쓴다.
const BLOCK_ROWS = 32;
const MAX_BLOCKS = 8;
let fileView = null;

// 전체 보기에서 최근 파일의 줄 순서만 재사용한다. DOM이나 읽음·댓글 상태는 저장하지 않는다.
const recentLayouts = new Map();
function layoutRows(f, keep) {
  const plain = state.full && !hidesDel(f) && !splits(f) && !state.collapsed.size;
  if (plain && recentLayouts.has(f)) return recentLayouts.get(f);
  const rows = [];
  const byKey = new Map();
  const changes = [];
  const hideDel = hidesDel(f);
  const split = splits(f);
  const add = (row) => {
    for (const cell of row.pair || [row]) {
      if (!cell?.key || cell.hidden) continue;
      byKey.set(cell.key, rows.length);
      if (cell.chg) changes.push(cell.key);
    }
    rows.push(row);
  };
  f.hunks.forEach((h, hi) => {
    const { lines } = h;
    if (f.hunks.length > 1 || lines[0]?.[2] > 1 || lines[0]?.[1] > 1) rows.push({ title: `${h.h} ${h.ctx}` });
    const visible = visibleLines(lines, keep);
    let until = -1;
    let prev = -1;
    const cell = (i) => {
      const t = lines[i][0];
      const key = keyOf(lines[i]);
      const delmark = prev < i - 1;
      const chg = (t !== ' ' || delmark) && (prev < 0 || lines[prev][0] === ' ');
      const skip = hideDel && t === '-';
      if (!skip) prev = i;
      if (skip && !keep.has(key)) return null;
      const hidden = i <= until;
      const folded = !hidden && state.collapsed.size > 0 && state.ranges[hi].has(i) && state.collapsed.has(`${f.id}:${hi}:${i}`);
      if (folded) until = state.ranges[hi].get(i);
      return { hi, i, key, chg, delmark, folded, hidden };
    };
    for (let i = 0; i < lines.length;) {
      if (!visible[i]) {
        const from = i;
        while (i < lines.length && !visible[i]) i++;
        if (from > until) rows.push({ hi, from, to: i });
        prev = i - 1;
      } else if (split && lines[i][0] !== ' ') {
        // 접기 범위는 원래 줄 순서로 계산하고, 삭제·추가를 짝지은 뒤 같은 블록에 둔다.
        const dels = [];
        const adds = [];
        while (i < lines.length && lines[i][0] !== ' ') {
          (lines[i][0] === '-' ? dels : adds).push(cell(i));
          i++;
        }
        for (let j = 0; j < Math.max(dels.length, adds.length); j++) {
          const pair = [dels[j], adds[j]];
          add({ pair, hidden: !pair.some((c) => c && !c.hidden) });
        }
      } else {
        const row = cell(i++);
        if (row) add(row);
      }
    }
  });
  const layout = { rows, byKey, changes };
  if (plain) {
    if (recentLayouts.size >= 3) recentLayouts.delete(recentLayouts.keys().next().value);
    recentLayouts.set(f, layout);
  }
  return layout;
}

function buildBlocks() {
  const view = fileView;
  const { f, diff, keep } = view;
  Object.assign(view, layoutRows(f, keep));
  view.blocks = [];
  view.mounted = new Set();
  const composer = diff.querySelector('.cc-composer');
  diff.replaceChildren();
  if (f.binary) diff.append(el('div', { class: 'hunk', text: '바이너리 파일이라 내용을 보여 주지 않습니다.' }));
  if (f.gone) diff.append(el('div', { class: 'hunk', text: '작업 트리에 이 파일이 없습니다(이름이 바뀌었거나 지워짐). 남은 코멘트만 보여 줍니다.' }));
  for (let start = 0; start < view.rows.length; start += BLOCK_ROWS) {
    const end = Math.min(view.rows.length, start + BLOCK_ROWS);
    let length = end - start;
    if (state.collapsed.size) for (let i = start; i < end; i++) if (view.rows[i].hidden) length--;
    const block = el('div', { class: 'diff-block', 'data-empty': !length, style: `height:${length * 1.55}em` });
    view.blocks.push(block);
    diff.append(block);
  }
  paintThreads(f);
  paintReads(f);
  if (composer) {
    const row = mountLine(composer.dataset.key);
    if (row) rowEnd(row).after(composer);
  }
}
function mountBlock(b) {
  const { blocks, mounted, f, rows, makeRow } = fileView;
  const block = blocks[b];
  if (!block || block.hasAttribute('data-empty')) return;
  if (mounted.delete(b)) { mounted.add(b); return; }
  mounted.add(b);
  const end = Math.min((b + 1) * BLOCK_ROWS, rows.length);
  const frag = document.createDocumentFragment();
  for (let j = b * BLOCK_ROWS; j < end; j++) {
    const row = rows[j];
    if (row.title !== undefined) frag.append(el('div', { class: 'hunk', text: row.title }));
    else if (row.from !== undefined) frag.append(el('button', {
      class: 'fold', type: 'button', 'data-h': row.hi, 'data-from': row.from, 'data-to': row.to,
      onclick: (e) => expandContext(row, e.currentTarget),
    }, `⋯ 바뀌지 않은 ${row.to - row.from}줄 펼치기`));
    else if (row.pair) row.pair.forEach((cell, i) => {
      if (cell) frag.append(makeRow(cell));
      if (!row.hidden && (!cell || cell.hidden)) frag.append(el('div', { class: i ? 'gap r' : 'gap l', 'aria-hidden': 'true' }));
    });
    else frag.append(makeRow(row));
  }
  block.style.height = '';
  block.append(frag);
  paintThreads(f, block);
  paintReads(f, block);
}
function mountLine(key) {
  const i = fileView.byKey.get(key);
  if (i === undefined) return null;
  mountBlock(Math.floor(i / BLOCK_ROWS));
  return document.getElementById(`${fileView.f.id}-${key}`);
}

// 실제 높이는 줄바꿈, 댓글, 화면 폭에 따라 달라진다. 지나간 블록은 측정한 높이를 남겨 둔다.
function fillViewport() {
  if (!fileView) return;
  const { blocks, mounted } = fileView;
  if (!blocks.length) return;
  const height = window.innerHeight;
  const first = lowerBound(blocks, (node) => node.getBoundingClientRect().bottom > -160);
  const end = lowerBound(blocks, (node) => node.getBoundingClientRect().top >= height + 160);
  const drop = [];
  // 최근에 오간 블록은 잠시 남겨 두되, 편집·선택·드래그 중인 블록은 회수하지 않는다.
  let size = mounted.size;
  for (let b = first; b < end; b++) if (!mounted.has(b) && !blocks[b].hasAttribute('data-empty')) size++;
  const selection = window.getSelection();
  for (const b of mounted) {
    if (size <= MAX_BLOCKS) break;
    if (b >= first && b < end) continue;
    const node = blocks[b];
    if (node.contains(document.activeElement) || node.querySelector('.cc-composer, .editing, .rd-from') || (selection && !selection.isCollapsed && selection.containsNode(node, true))) continue;
    drop.push([b, node.getBoundingClientRect().height]);
    size--;
  }
  const target = fileView.anchor;
  fileView.anchor = null;
  const anchor = target?.isConnected ? target : blocks.slice(first, end).find((node) => node.firstChild) || blocks[first];
  const before = anchor?.getBoundingClientRect().top;
  // 긴 줄이 DOM에서 빠져도 가로 스크롤 위치와 줄 배경 폭을 유지한다.
  const { diff } = fileView;
  if (drop.length && diff.classList.contains('nowrap') && diff.scrollWidth > diff.clientWidth) {
    diff.style.setProperty('--widest', diff.scrollWidth + 'px');
  }
  for (const [b, h] of drop) {
    blocks[b].style.height = h + 'px';
    blocks[b].replaceChildren();
    mounted.delete(b);
  }
  for (let b = first; b < end; b++) mountBlock(b);
  // 화면 위에서 블록을 펼쳤을 때 이미 읽던 줄이 움직이지 않게 한다.
  if (anchor) {
    const dy = anchor.getBoundingClientRect().top - before;
    if (Math.abs(dy) > .5) window.scrollBy(0, dy);
  }
}
function lowerBound(items, test) {
  let lo = 0;
  let hi = items.length;
  while (lo < hi) {
    const mid = (lo + hi) >>> 1;
    if (test(items[mid])) hi = mid;
    else lo = mid + 1;
  }
  return lo;
}
