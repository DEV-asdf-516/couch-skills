import { escapeXml, labelWidth } from './chart.mjs';

export const diagramsOf = (report) => report.diagrams ?? [];

const round = (value) => Math.round(value * 10) / 10;

export function flowProblems(diagram) {
  const found = [];
  const ids = new Set();
  diagram.nodes.forEach((node, i) => {
    if (ids.has(node.id)) found.push({ pointer: `/nodes/${i}/id`, message: `duplicate node ${node.id} in diagram ${diagram.id}`, field: 'id' });
    ids.add(node.id);
  });
  const linked = new Set();
  const pairs = new Set();
  diagram.edges.forEach((edge, i) => {
    for (const end of ['from', 'to']) {
      if (!ids.has(edge[end])) found.push({ pointer: `/edges/${i}/${end}`, message: `edge ${i} in diagram ${diagram.id} points to missing node ${edge[end]}`, field: end });
    }
    if (edge.from === edge.to) found.push({ pointer: `/edges/${i}`, message: `edge ${i} in diagram ${diagram.id} loops on node ${edge.from}`, field: 'to' });
    const pair = `${edge.from}\u0000${edge.to}`;
    if (pairs.has(pair)) found.push({ pointer: `/edges/${i}`, message: `edge ${edge.from} -> ${edge.to} appears twice in diagram ${diagram.id}`, field: 'to' });
    pairs.add(pair);
    linked.add(edge.from).add(edge.to);
  });
  diagram.nodes.forEach((node, i) => {
    if (!linked.has(node.id)) found.push({ pointer: `/nodes/${i}`, message: `node ${node.id} in diagram ${diagram.id} has no edge`, field: 'nodes' });
  });
  if (!found.length && layers(diagram) === null) found.push({ pointer: '/edges', message: `diagram ${diagram.id} has a cycle; a flow diagram reads in one direction`, field: 'edges' });
  return found;
}

function layers(diagram) {
  const incoming = new Map(diagram.nodes.map((n) => [n.id, []]));
  for (const edge of diagram.edges) incoming.get(edge.to)?.push(edge.from);
  const layer = new Map();
  const state = new Map();
  const visit = (id) => {
    if (state.get(id) === 'open') return false;
    if (layer.has(id)) return true;
    state.set(id, 'open');
    let depth = 0;
    for (const from of incoming.get(id)) {
      if (!visit(from)) return false;
      depth = Math.max(depth, layer.get(from) + 1);
    }
    state.set(id, 'done');
    layer.set(id, depth);
    return true;
  };
  return diagram.nodes.every((n) => visit(n.id)) ? layer : null;
}

function ordered(diagram, layer) {
  const count = Math.max(...layer.values()) + 1;
  const rows = Array.from({ length: count }, () => []);
  diagram.nodes.forEach((node) => rows[layer.get(node.id)].push(node));
  const position = new Map();
  rows.forEach((row, k) => {
    const weight = (node) => {
      const from = diagram.edges.filter((e) => e.to === node.id && layer.get(e.from) === k - 1).map((e) => position.get(e.from));
      return from.length ? from.reduce((a, b) => a + b, 0) / from.length : Infinity;
    };
    const weights = new Map(row.map((node) => [node.id, k > 0 ? weight(node) : 0]));
    row.sort((a, b) => (weights.get(a.id) === weights.get(b.id) ? 0 : weights.get(a.id) < weights.get(b.id) ? -1 : 1));
    row.forEach((node, i) => position.set(node.id, i));
  });
  return rows;
}

function wrap(label, max, size) {
  const lines = [];
  for (const word of label.split(/\s+/).filter(Boolean)) {
    const joined = lines.length ? `${lines.at(-1)} ${word}` : null;
    if (joined !== null && labelWidth(joined, size) <= max) lines[lines.length - 1] = joined;
    else lines.push(word);
  }
  return lines;
}

export function flowLayout(diagram, report, tokens, direction) {
  const t = tokens.diagram;
  const entities = new Map(report.entities.map((e) => [e.id, e]));
  const rows = ordered(diagram, layers(diagram));
  const wide = direction === 'wide';
  const room = (count, total, gap) => Math.min(t.maxTextWidth, (total - (count - 1) * gap) / count - 2 * t.padX);
  const sized = rows.map((row) => {
    const avail = wide ? room(rows.length, t.wideWidth, t.layerGap) : room(row.length, t.narrowWidth, t.nodeGap);
    return row.map((node) => {
      const label = entities.get(node.entityRef)?.text ?? '';
      const words = wrap(label, avail, t.labelSize);
      const lines = words.length ? words : [''];
      const text = Math.max(...lines.map((line) => labelWidth(line, t.labelSize)));
      return { node, label, lines, overflow: text > avail || lines.length > t.maxLines, w: round(text + 2 * t.padX), h: lines.length * t.lineHeight + 2 * t.padY };
    });
  });
  const boxes = [];
  let used;
  let width;
  let height;
  if (wide) {
    const columns = sized.map((col) => Math.max(...col.map((b) => b.w)));
    const stack = (col) => col.reduce((a, b) => a + b.h, 0) + (col.length - 1) * t.nodeGap;
    used = columns.reduce((a, b) => a + b, 0) + t.layerGap * (columns.length - 1);
    width = t.wideWidth;
    height = Math.max(...sized.map(stack));
    let x = (width - used) / 2;
    sized.forEach((col, k) => {
      let y = (height - stack(col)) / 2;
      for (const box of col) {
        boxes.push({ ...box, x: round(x + (columns[k] - box.w) / 2), y: round(y) });
        y += box.h + t.nodeGap;
      }
      x += columns[k] + t.layerGap;
    });
  } else {
    const span = (row) => row.reduce((a, b) => a + b.w, 0) + (row.length - 1) * t.nodeGap;
    const tall = sized.map((row) => Math.max(...row.map((b) => b.h)));
    used = Math.max(...sized.map(span));
    width = t.narrowWidth;
    height = tall.reduce((a, b) => a + b, 0) + (sized.length - 1) * t.layerGap;
    let y = 0;
    sized.forEach((row, k) => {
      let x = (width - span(row)) / 2;
      for (const box of row) {
        boxes.push({ ...box, x: round(x), y: round(y + (tall[k] - box.h) / 2) });
        x += box.w + t.nodeGap;
      }
      y += tall[k] + t.layerGap;
    });
  }
  return { width, height: round(height), used, boxes: new Map(boxes.map((b) => [b.node.id, b])), edges: edgesOf(diagram, boxes, t, direction) };
}

function edgesOf(diagram, list, t, direction) {
  const boxes = new Map(list.map((b) => [b.node.id, b]));
  return diagram.edges.map((edge) => {
    const a = boxes.get(edge.from);
    const b = boxes.get(edge.to);
    const [x1, y1, x2, y2] =
      direction === 'wide' ? [a.x + a.w, a.y + a.h / 2, b.x, b.y + b.h / 2] : [a.x + a.w / 2, a.y + a.h, b.x + b.w / 2, b.y];
    const length = Math.hypot(x2 - x1, y2 - y1);
    const [dx, dy] = [(x2 - x1) / length, (y2 - y1) / length];
    const [bx, by] = [x2 - dx * t.arrow, y2 - dy * t.arrow];
    const [px, py] = [(-dy * t.arrow) / 2, (dx * t.arrow) / 2];
    return {
      edge,
      line: [x1, y1, bx, by].map(round),
      head: [[x2, y2], [bx + px, by + py], [bx - px, by - py]].map((p) => p.map(round)),
    };
  });
}

function enters([x1, y1, x2, y2], box) {
  const [dx, dy] = [x2 - x1, y2 - y1];
  let [start, end] = [0, 1];
  for (const [p, q] of [[-dx, x1 - box.x], [dx, box.x + box.w - x1], [-dy, y1 - box.y], [dy, box.y + box.h - y1]]) {
    if (p === 0) {
      if (q <= 0) return false;
    } else if (p < 0) start = Math.max(start, q / p);
    else end = Math.min(end, q / p);
  }
  return end - start > 1e-9;
}

function crossings(layout) {
  const found = [];
  for (const { edge, line } of layout.edges) {
    for (const box of layout.boxes.values()) {
      if (box.node.id === edge.from || box.node.id === edge.to) continue;
      if (enters(line, box)) found.push({ edge, box });
    }
  }
  return found;
}

function svg(diagram, layout, palette, t, direction) {
  const nodes = [...layout.boxes.values()].map((box) =>
    [
      `<g data-ref="${escapeXml(box.node.id)}">`,
      `<rect x="${box.x}" y="${box.y}" width="${box.w}" height="${box.h}" rx="4" fill="none" stroke="${palette[box.node.color ?? 'neutral']}" stroke-width="1.5"></rect>`,
      `<text text-anchor="middle" font-size="${t.labelSize}" fill="currentColor">${box.lines
        .map((line, i) => `<tspan x="${round(box.x + box.w / 2)}" y="${round(box.y + t.padY + i * t.lineHeight + t.lineHeight / 2 + t.labelSize / 3)}">${escapeXml(line)}</tspan>`)
        .join('')}</text>`,
      '</g>',
    ].join(''),
  );
  const edges = layout.edges.map(
    ({ line: [x1, y1, x2, y2], head }) =>
      `<g><line x1="${x1}" y1="${y1}" x2="${x2}" y2="${y2}" stroke="currentColor" stroke-width="1.2"></line><polygon points="${head.map((p) => p.join(',')).join(' ')}" fill="currentColor"></polygon></g>`,
  );
  return [
    `<svg role="img" data-kind="flow" class="flow-${direction}" viewBox="0 0 ${layout.width} ${layout.height}" xmlns="http://www.w3.org/2000/svg">`,
    `<title>${escapeXml(diagram.title)}</title>`,
    ...edges,
    ...nodes,
    '</svg>',
  ].join('');
}

export function flowSvg(diagram, report, profile) {
  const t = profile.tokens.diagram;
  return ['wide', 'narrow'].map((direction) => svg(diagram, flowLayout(diagram, report, profile.tokens, direction), profile.palette, t, direction)).join('');
}

export function flowMermaid(diagram, report) {
  const entities = new Map(report.entities.map((e) => [e.id, e]));
  const key = new Map(diagram.nodes.map((node, i) => [node.id, `n${i + 1}`]));
  const oneLine = (text) => text.replace(/\s+/g, ' ').trim();
  const label = (node) => oneLine(entities.get(node.entityRef)?.text ?? '').replace(/["`]/g, (ch) => (ch === '"' ? '#quot;' : '#96;'));
  return [
    '```mermaid',
    ...(diagram.hideTitle ? [] : ['---', `title: ${JSON.stringify(oneLine(diagram.title))}`, '---']),
    'flowchart LR',
    ...diagram.nodes.map((node) => `  ${key.get(node.id)}["${label(node)}"]`),
    ...diagram.edges.map((edge) => `  ${key.get(edge.from)} --> ${key.get(edge.to)}`),
    '```',
  ].join('\n');
}

export function diagramFit(report, profile) {
  const t = profile.tokens.diagram;
  const found = [];
  diagramsOf(report).forEach((diagram, i) => {
    if (diagram.kind === 'mermaid') return;
    const pointer = `/diagrams/${i}`;
    if (diagram.nodes.length > t.maxNodes) {
      found.push({ pointer: `${pointer}/nodes`, message: `diagram ${diagram.id} has ${diagram.nodes.length} nodes, above ${t.maxNodes}; split the diagram`, field: 'nodes' });
      return;
    }
    diagram.nodes.forEach((node, j) => {
      if (node.color !== undefined && !(node.color in profile.palette)) found.push({ pointer: `${pointer}/nodes/${j}/color`, message: `${node.color} is not in the palette`, field: 'color' });
    });
    const names = new Map(report.entities.map((e) => [e.id, e.text]));
    if (flowProblems(diagram).length || diagram.nodes.some((n) => !names.has(n.entityRef))) return;
    const blank = diagram.nodes.filter((n) => !names.get(n.entityRef).trim());
    for (const node of blank) found.push({ pointer: `${pointer}/nodes`, message: `node ${node.id} has a blank name; give its entity visible text`, field: 'nodes' });
    if (blank.length) return;
    const limits = { wide: t.wideWidth, narrow: t.narrowWidth };
    for (const direction of ['wide', 'narrow']) {
      const layout = flowLayout(diagram, report, profile.tokens, direction);
      const tooLong = [...layout.boxes.values()].filter((box) => box.overflow);
      for (const box of tooLong) {
        found.push({ pointer: `${pointer}/nodes`, message: `node ${box.node.id} name "${box.label}" does not fit in ${t.maxLines} lines of its ${direction} layout; shorten the name or split the diagram`, field: 'nodes' });
      }
      if (!tooLong.length && layout.used > limits[direction]) {
        found.push({ pointer: `${pointer}/nodes`, message: `diagram ${diagram.id} needs ${round(layout.used)} of ${limits[direction]} units in its ${direction} layout; shorten node names or split the diagram`, field: 'nodes' });
      }
      for (const { edge, box } of crossings(layout)) {
        found.push({ pointer: `${pointer}/edges`, message: `edge ${edge.from} -> ${edge.to} crosses node ${box.node.id} in the ${direction} layout; add an intermediate node or split the diagram`, field: 'edges' });
      }
    }
  });
  return found;
}
