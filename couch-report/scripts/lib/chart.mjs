import { readFileSync } from 'node:fs';
import { add, div, isZero, mul, parseDecimal, roundDecimal, sub } from './decimal.mjs';
import { diagramFit } from './diagram.mjs';

const profile = JSON.parse(readFileSync(new URL('../../rules/profiles/default.json', import.meta.url), 'utf8'));
const DIRECTIONAL = new Set(['increase', 'decrease']);
const isCategory = (color) => color.startsWith('category-');

export const escapeXml = (text) => text.replace(/[&<>"]/g, (ch) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[ch]);

const compare = (a, b) => {
  const d = sub(a, b);
  return d.n > 0n ? 1 : d.n < 0n ? -1 : 0;
};

export function labelWidth(text, size) {
  let tenths = 0;
  for (const ch of text) tenths += /\p{Script=Hangul}/u.test(ch) ? 10 : 6;
  return (tenths * size) / 10;
}

export function chartLabels(chart, report) {
  const metrics = new Map(report.metrics.map((m) => [m.id, m]));
  const entities = new Map(report.entities.map((e) => [e.id, e]));
  const subjects = chart.items.map((item) => metrics.get(item.metricRef)?.subject);
  return chart.items.map((item) => {
    const metric = metrics.get(item.metricRef);
    if (!metric) return { item, metric: null };
    const entity = entities.get(metric.subject)?.text ?? '';
    const repeated = subjects.filter((s) => s === metric.subject).length > 1;
    return { item, metric, name: repeated ? `${entity} ${metric.period}` : entity, value: `${metric.value}${metric.unit}` };
  });
}

function layout(chart, report, tokens) {
  const rows = chartLabels(chart, report);
  const { width, nameColumn, valueColumn, barHeight, rowHeight, labelSize } = tokens.chart;
  const barMax = width - nameColumn - valueColumn;
  const values = rows.map((r) => parseDecimal(r.metric.value));
  const max = values.reduce((a, b) => (compare(a, b) >= 0 ? a : b));
  return {
    height: rows.length * rowHeight,
    rows: rows.map((row, i) => {
      const length = isZero(max) ? '0' : roundDecimal(mul(div(values[i], max), parseDecimal(String(barMax))), 1, 'half-up');
      return {
        ...row,
        top: i * rowHeight + (rowHeight - barHeight) / 2,
        baseline: i * rowHeight + rowHeight / 2 + labelSize / 3,
        length,
        nameFits: labelWidth(row.name, labelSize) <= nameColumn - 4,
        valueFits: labelWidth(row.value, labelSize) <= valueColumn - 4,
      };
    }),
  };
}

export function chartSvg(chart, report, profileArg) {
  const { tokens, palette } = profileArg;
  const { width, nameColumn, barHeight, labelSize } = tokens.chart;
  const { height, rows } = layout(chart, report, tokens);
  const bars = rows.map((row) => {
    const valueAt = roundDecimal(add(parseDecimal(row.length), parseDecimal(String(nameColumn + 4))), 1, 'half-up');
    return [
      `<g data-ref="${escapeXml(row.item.metricRef)}">`,
      `<text x="${nameColumn - 4}" y="${row.baseline}" text-anchor="end" font-size="${labelSize}" fill="currentColor">${escapeXml(row.name)}</text>`,
      `<rect x="${nameColumn}" y="${row.top}" width="${row.length}" height="${barHeight}" fill="${palette[row.item.color]}"></rect>`,
      `<text x="${valueAt}" y="${row.baseline}" font-size="${labelSize}" fill="currentColor">${escapeXml(row.value)}</text>`,
      '</g>',
    ].join('');
  });
  return [
    `<svg role="img" viewBox="0 0 ${width} ${height}" xmlns="http://www.w3.org/2000/svg">`,
    `<title>${escapeXml(chart.title)}</title>`,
    ...bars,
    '</svg>',
  ].join('');
}

function eachChart(report, visit) {
  const found = [];
  report.charts.forEach((chart, i) => visit(chart, `/charts/${i}`, found));
  return found;
}

const metricOf = (report, id) => report.metrics.find((m) => m.id === id);

export function directLabels(context, rule) {
  if (context.doc) return svgBars(context.doc).filter((bar) => !bar.labelled).map((bar) => ({ ...bar.at, message: bar.flow ? 'diagram node has no single direct name label' : 'bar has no direct name and value label', field: 'svg' }));
  const { report } = context;
  return eachChart(report, (chart, pointer, found) =>
    chart.items.forEach((item, j) => {
      const metric = metricOf(report, item.metricRef);
      if (!metric) return;
      const entity = report.entities.find((e) => e.id === metric.subject);
      if (!metric.unit.trim() || !entity) {
        found.push({ pointer: `${pointer}/items/${j}`, message: `bar ${item.id} cannot show ${entity ? 'a unit' : 'a name'} beside its value`, field: 'metricRef' });
      }
    }),
  );
}

export function hiddenData(context, rule) {
  const digits = new RegExp(rule.patterns.value, 'u');
  if (context.doc) {
    return svgBars(context.doc, true).filter((svg) => svg.hidden.length).map((svg) => ({ ...svg.at, message: `value "${svg.hidden[0]}" appears only in a title or title attribute`, field: 'svg' }));
  }
  return eachChart(context.report, (chart, pointer, found) => {
    if (digits.test(chart.title) || /\{[mc]:/.test(chart.title)) found.push({ pointer: `${pointer}/title`, message: `chart ${chart.id} carries values in its title; values belong in bar labels`, field: 'title' });
  });
}

export function sameReference({ report }) {
  return eachChart(report, (chart, pointer, found) => {
    const seen = new Set();
    chart.items.forEach((item, j) => {
      const at = `${pointer}/items/${j}/metricRef`;
      if (!metricOf(report, item.metricRef)) found.push({ pointer: at, message: `bar ${item.id} must reference a metric so its label and bar share one source`, field: 'metricRef' });
      else if (seen.has(item.metricRef)) found.push({ pointer: at, message: `metric ${item.metricRef} is drawn twice in chart ${chart.id}`, field: 'metricRef' });
      seen.add(item.metricRef);
    });
  });
}

export function paletteColors({ doc }) {
  const approved = new Set(Object.values(profile.palette));
  return svgShapes(doc)
    .filter((shape) => !approved.has(shape.fill))
    .map((shape) => ({ ...shape.at, message: `fill ${shape.fill} is not an approved palette color`, field: 'fill' }));
}

export function oneColorPerItem({ report }) {
  return eachChart(report, (chart, pointer, found) => {
    const used = new Map();
    chart.items.forEach((item, j) => {
      if (!isCategory(item.color)) return;
      if (used.has(item.color)) found.push({ pointer: `${pointer}/items/${j}/color`, message: `${item.color} already marks ${used.get(item.color)} in chart ${chart.id}`, field: 'color' });
      else used.set(item.color, item.id);
    });
  });
}

export function consistentColors({ report }) {
  const byMetric = new Map();
  const byCategory = new Map();
  return eachChart(report, (chart, pointer, found) =>
    chart.items.forEach((item, j) => {
      const at = `${pointer}/items/${j}/color`;
      const subject = metricOf(report, item.metricRef)?.subject;
      const earlier = byMetric.get(item.metricRef);
      if (earlier && earlier !== item.color) found.push({ pointer: at, message: `metric ${item.metricRef} is ${earlier} in another chart`, field: 'color' });
      byMetric.set(item.metricRef, earlier ?? item.color);
      if (!isCategory(item.color) || subject === undefined) return;
      const owner = byCategory.get(item.color);
      if (owner && owner.chart !== chart.id && owner.subject !== subject) found.push({ pointer: at, message: `${item.color} marks ${owner.subject} in another chart`, field: 'color' });
      if (!owner) byCategory.set(item.color, { chart: chart.id, subject });
    }),
  );
}

export function semanticColors({ report }) {
  return eachChart(report, (chart, pointer, found) => {
    const subjects = new Set(chart.items.map((item) => metricOf(report, item.metricRef)?.subject));
    const categorical = subjects.size > 1 || chart.items.some((item) => isCategory(item.color));
    chart.items.forEach((item, j) => {
      if (!DIRECTIONAL.has(item.color)) return;
      const at = `${pointer}/items/${j}/color`;
      const previous = metricOf(report, chart.items[j - 1]?.metricRef);
      const metric = metricOf(report, item.metricRef);
      if (categorical || !previous || !metric) {
        found.push({ pointer: at, message: `${item.color} marks a change from the previous bar, not a category`, field: 'color' });
        return;
      }
      const base = parseDecimal(previous.value);
      const moved = compare(parseDecimal(metric.value), base);
      if (!isZero(base) && moved !==(item.color === 'increase' ? 1 : -1)) found.push({ pointer: at, message: `${item.color} does not match the change from ${previous.id} to ${metric.id}`, field: 'color' });
    });
  });
}

export function chartFit({ report }) {
  const categories = Object.keys(profile.palette).filter(isCategory);
  const charts = eachChart(report, (chart, pointer, found) => {
    const usedCategories = chart.items.filter((item) => isCategory(item.color));
    const unknown = usedCategories.find((item) => !categories.includes(item.color));
    if (usedCategories.length > categories.length || unknown) {
      found.push({ pointer: `${pointer}/items`, message: `chart ${chart.id} needs more than ${categories.length} category colors; split the chart or use a table`, field: 'items' });
      return;
    }
    if (chart.items.some((item) => !metricOf(report, item.metricRef))) return;
    layout(chart, report, profile.tokens).rows.forEach((row, j) => {
      if (!row.nameFits || !row.valueFits) {
        found.push({ pointer: `${pointer}/items/${j}`, message: `label "${row.nameFits ? row.value : row.name}" does not fit beside its bar at ${profile.tokens.chart.minViewport}px; split the chart or use a table`, field: 'items' });
      }
    });
  });
  return [...charts, ...diagramFit(report, profile)];
}

export function chartNeutrals({ doc }) {
  const neutrals = new Set(Object.values(profile.tokens.themes).flatMap((t) => Object.values(t)));
  return svgShapes(doc)
    .filter((shape) => neutrals.has(shape.fill))
    .map((shape) => ({ ...shape.at, message: `fill ${shape.fill} is a text, rule or background color`, field: 'fill' }));
}

const at = (element) => ({ line: element.line, column: element.column, astPath: element.astPath });
const textOf = (node) => (node.value ?? '') + (node.childNodes ?? []).map(textOf).join('');

function svgShapes(doc) {
  return doc.elements
    .filter((e) => ['rect', 'line'].includes(e.tag) && e.ancestors.some((a) => a.tag === 'svg'))
    .map((e) => ({ fill: (e.attrs.fill ?? e.attrs.stroke ?? '').trim().toLowerCase(), at: at(e) }))
    .filter((shape) => shape.fill && shape.fill !== 'none' && shape.fill !== 'currentcolor');
}

function svgBars(doc, perSvg = false) {
  if (perSvg) {
    return doc.svgs.filter((svg) => svg.attrs['data-kind'] !== 'flow').map((svg) => {
      const inside = doc.elements.filter((e) => e.ancestors.includes(svg));
      const shown = inside.filter((e) => e.tag === 'text').map((e) => textOf(e.node)).join(' ');
      const hiddenText = [...inside.filter((e) => e.tag === 'title').map((e) => textOf(e.node)), ...[svg, ...inside].map((e) => e.attrs.title ?? '')].join(' ');
      const hidden = (hiddenText.match(/\p{Nd}[\p{Nd},.]*/gu) ?? []).filter((value) => !shown.includes(value));
      return { at: at(svg), hidden };
    });
  }
  return doc.elements
    .filter((e) => e.tag === 'rect' && e.ancestors.some((a) => a.tag === 'svg'))
    .map((rect) => {
      const group = rect.ancestors.at(-1);
      const texts = doc.elements.filter((e) => e.tag === 'text' && group.tag !== 'svg' && e.ancestors.includes(group)).map((e) => textOf(e.node).trim());
      const flow = rect.ancestors.some((a) => a.tag === 'svg' && a.attrs['data-kind'] === 'flow');
      const labelled = flow ? texts.filter(Boolean).length === 1 : texts.filter(Boolean).length >= 2 && texts.some((t) => /\p{Nd}/u.test(t));
      return { at: at(rect), labelled, flow };
    });
}
