import { normalizeDisplay } from '../text.mjs';

export const SOURCES_HEADING = /^(출처|참고|근거)/;

export const PLACEHOLDER = '\uFFFC';
export const ACTION_FIELDS = {
  조치: { role: 'action', field: 'do' },
  '예상 효과': { role: 'effect', field: 'effect' },
  '예상 절감': { role: 'effect', field: 'effect' },
  '산정 조건': { role: 'condition', field: 'conditions' },
  현황: { role: 'status', field: 'status' },
};
export const PLAIN_LABEL = new RegExp(`^(${Object.keys(ACTION_FIELDS).join('|')}):`);

export const stripNumbering = (title) => title.replace(/^\s*\d+(?:-\d+)?\.\s*/, '').trim();

export function createModel(kind, file, source) {
  const lineStarts = [0];
  for (let i = 0; i < source.length; i++) if (source[i] === '\n') lineStarts.push(i + 1);
  const position = (offset) => {
    let lo = 0;
    let hi = lineStarts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (lineStarts[mid] <= offset) lo = mid;
      else hi = mid - 1;
    }
    return { line: lo + 1, column: offset - lineStarts[lo] + 1 };
  };
  return {
    kind,
    file,
    source,
    position,
    blocks: [],
    links: [],
    strongs: [],
    anchors: new Map(),
    duplicateIds: [],
    outOfScope: [],
    rules: [],
    elements: [],
    svgs: [],
    sentences: [],
    pendingIds: [],
  };
}

export function makeUnit(m, pieces, astPath) {
  let raw = '';
  const bases = [];
  for (const piece of pieces) {
    bases.push({ at: raw.length, start: piece.start, fixed: piece.fixed });
    raw += piece.raw;
  }
  const { text, toSource } = normalizeDisplay(raw);
  if (!text.replaceAll(PLACEHOLDER, '').trim()) return null;
  const offset = (index) => {
    const r = toSource(index);
    let base = bases[0];
    for (const b of bases) if (b.at <= r) base = b;
    return base.fixed ? base.start : base.start + (r - base.at);
  };
  const pos = (index) => m.position(offset(index));
  const protectedText = pieces.filter(p => p.fixed).map(p => p.identity);
  return { text, protectedText, astPath, pos, ...pos(Math.max(0, text.search(/\S/))) };
}

export const units = (m, lines, astPath) => lines.map((pieces) => makeUnit(m, pieces, astPath)).filter(Boolean);

export function anchorTo(m, id, block, at) {
  if (m.anchors.has(id)) m.duplicateIds.push({ id, ...at });
  else m.anchors.set(id, { block, ...at });
}

export function pushHeading(m, block) {
  m.blocks.push(block);
  for (const pending of m.pendingIds.splice(0)) anchorTo(m, pending.id, block, pending);
  if (block.unit) {
    const slug = block.unit.text.trim().toLowerCase().replace(/[^\p{L}\p{N}\s-]/gu, '').replace(/\s+/g, '-');
    if (!m.anchors.has(slug)) m.anchors.set(slug, { block, line: block.line, column: block.column, slug: true });
  }
}

export function assignRoles(m) {
  let zone = 'front';
  let previous = null;
  const add = (unit, role, field) =>
    m.sentences.push({
      text: role === 'claim' && field === 'claim' && unit.text.includes('→') ? unit.text.slice(0, unit.text.indexOf('→')) : unit.text,
      role,
      field,
      raw: unit.text,
      protectedText: unit.protectedText,
      nodes: [],
      action: undefined,
      line: unit.line,
      column: unit.column,
      astPath: unit.astPath,
      pos: unit.pos,
    });
  for (const block of m.blocks) {
    block.zone = zone;
    if (block.type === 'heading') {
      const title = stripNumbering(block.unit?.text ?? '');
      if (block.depth === 1) zone = 'title';
      else if (block.depth === 2) zone = SOURCES_HEADING.test(title) ? 'sources' : 'body';
      else if (block.depth === 3 && zone !== 'body' && zone !== 'sources') zone = title === '요약' ? 'summary' : title === '권장 조치안' ? 'recommend' : zone;
      block.zone = zone;
    } else if (block.type === 'paragraph') {
      block.meta = previous?.type === 'heading' && previous.depth === 1;
      if (!block.meta && zone !== 'sources') for (const unit of block.units) add(unit, zone === 'summary' ? 'summary' : 'claim', 'text');
    } else if (block.type === 'list' && zone !== 'sources') {
      const visit = (item, inherited) => {
        const spec = item.field ? ACTION_FIELDS[item.field] : null;
        const role = inherited ?? (zone === 'summary' || zone === 'recommend' ? 'summary' : spec ? spec.role : 'claim');
        const field = inherited === 'item' ? 'items' : inherited ? 'conditions' : spec ? spec.field : 'claim';
        const finding = !inherited && !spec && role === 'claim';
        item.units.forEach((unit, i) => (finding && i > 0 ? add(unit, 'condition', 'conditions') : add(unit, role, field)));
        for (const child of item.sub) visit(child, spec ? spec.role : role === 'summary' ? 'summary' : finding || role === 'item' ? 'item' : 'claim');
      };
      for (const item of block.items) visit(item, null);
    } else if (block.type === 'dl') {
      for (const field of block.fields) {
        const spec = ACTION_FIELDS[field.label];
        const role = spec ? spec.role : 'claim';
        for (const unit of [...field.units, ...field.sub.flatMap((s) => s.units)]) add(unit, role, spec ? spec.field : 'text');
      }
    }
    previous = block;
  }
}
