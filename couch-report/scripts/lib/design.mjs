import { readFileSync } from 'node:fs';

const profile = JSON.parse(readFileSync(new URL('../../rules/profiles/default.json', import.meta.url), 'utf8'));
const NAMED = { white: '#ffffff', black: '#000000', ivory: '#fffff0', beige: '#f5f5dc', linen: '#faf0e6', oldlace: '#fdf5e6', cornsilk: '#fff8dc', seashell: '#fff5ee', floralwhite: '#fffaf0', antiquewhite: '#faebd7', lemonchiffon: '#fffacd', wheat: '#f5deb3' };
const COLOR = /#[0-9a-f]{3,8}\b|rgba?\([^)]*\)|hsla?\([^)]*\)|\b[a-z]+\b/gi;
const GRID_CELLS = new Set(['dt', 'dd', 'th', 'td']);
const TABLE_PARTS = new Set(['table', 'thead', 'tbody', 'tfoot', 'tr', 'th', 'td', 'caption', 'colgroup', 'col']);

const at = (node) => ({ line: node.line, column: node.column, astPath: node.astPath });

function compounds(selector) {
  return (selector ?? '').split(',').map((part) => {
    const last = part.trim().split(/\s*[\s>+~]\s*(?![^[]*\])/).at(-1) ?? '';
    return {
      text: part.trim(),
      type: /^[a-z][a-z0-9-]*/i.exec(last)?.[0].toLowerCase() ?? null,
      classes: [...last.matchAll(/\.([\w-]+)/g)].map((m) => m[1]),
      id: /#([\w-]+)/.exec(last)?.[1] ?? null,
      pseudoElement: /::?(before|after)\b/i.test(last),
    };
  });
}

const themeOf = (rule) =>
  /prefers-color-scheme\s*:\s*dark/i.test(rule.media ?? '') || /data-theme\s*=\s*["']?dark/i.test(rule.selector ?? '') ? 'dark' : 'light';

function variables(doc) {
  const vars = { light: {}, dark: {} };
  for (const rule of doc.rules) {
    for (const d of rule.decls) if (d.property.startsWith('--')) vars[themeOf(rule)][d.property] = d.value;
  }
  return vars;
}

function resolve(value, vars, theme) {
  return value.replace(/var\(\s*(--[\w-]+)\s*(?:,([^)]*))?\)/g, (_, name, fallback) => vars[theme][name] ?? vars.light[name] ?? fallback ?? '');
}

function parseColor(text) {
  const token = text.trim().toLowerCase();
  const hex = NAMED[token] ?? token;
  if (/^#[0-9a-f]{3}$/.test(hex)) return [1, 2, 3].map((i) => parseInt(hex[i] + hex[i], 16));
  if (/^#[0-9a-f]{6}([0-9a-f]{2})?$/.test(hex)) return [1, 3, 5].map((i) => parseInt(hex.slice(i, i + 2), 16));
  const rgb = /^rgba?\(\s*([\d.]+)[\s,]+([\d.]+)[\s,]+([\d.]+)/.exec(token);
  if (rgb) return rgb.slice(1, 4).map(Number);
  return null;
}

function colors(value) {
  return (value.match(COLOR) ?? []).map(parseColor).filter(Boolean);
}

function hsl([r, g, b]) {
  const [R, G, B] = [r / 255, g / 255, b / 255];
  const max = Math.max(R, G, B);
  const min = Math.min(R, G, B);
  const l = (max + min) / 2;
  if (max === min) return { h: 0, s: 0, l };
  const d = max - min;
  const s = l > 0.5 ? d / (2 - max - min) : d / (max + min);
  const h = max === R ? ((G - B) / d + (G < B ? 6 : 0)) * 60 : max === G ? ((B - R) / d + 2) * 60 : ((R - G) / d + 4) * 60;
  return { h, s, l };
}

const sameColor = (a, b) => a && b && a.every((v, i) => Math.abs(v - b[i]) <= 2);
const isCream = (c) => {
  const { h, s, l } = hsl(c);
  return l > 0.85 && l < 0.995 && s > 0.1 && h >= 20 && h <= 70;
};
const px = (value) => {
  const m = /(-?[\d.]+)px/.exec(value);
  return m ? Number(m[1]) : null;
};
const isNone = (value) => /^(none|0|initial|unset|inherit|transparent|normal)$/i.test(value.trim());

function declarationsOf(doc) {
  const vars = variables(doc);
  return doc.rules.flatMap((rule) =>
    rule.decls.map((d) => ({ ...d, rule, theme: themeOf(rule), resolved: resolve(d.value, vars, themeOf(rule)), targets: rule.element ? [{ type: rule.element.tag, classes: [], id: null, pseudoElement: false }] : compounds(rule.selector) })),
  );
}

function matches(target, element) {
  if (target.type && target.type !== element.tag) return false;
  const classes = (element.attrs.class ?? '').split(/\s+/);
  if (target.classes.some((c) => !classes.includes(c))) return false;
  return !target.id || target.id === element.attrs.id;
}

function stylesOf(doc, element, decls) {
  return decls.filter((d) => (d.rule.element ? d.rule.element === element : d.targets.some((t) => !t.pseudoElement && matches(t, element))));
}

export function fontFamily({ doc }, rule) {
  const serif = new RegExp(rule.patterns.serif, 'i');
  return declarationsOf(doc)
    .filter((d) => (d.property === 'font-family' || d.property === 'font') && serif.test(d.resolved.replace(/sans-serif/gi, '')))
    .map((d) => ({ ...at(d), message: `serif font in ${d.property}: ${d.value}`, field: d.property }));
}

export function layoutWidth({ doc }, rule) {
  const found = [];
  for (const d of declarationsOf(doc)) {
    const gridTarget = d.targets.every((t) => ['dl', 'dt', 'dd', 'table'].includes(t.type));
    if (d.property === 'max-width' && px(d.resolved) > rule.patterns.maxWidth) found.push({ ...at(d), message: `max-width ${d.value} exceeds ${rule.patterns.maxWidth}px`, field: d.property });
    if (['column-count', 'columns'].includes(d.property) && !/^auto$/i.test(d.resolved)) found.push({ ...at(d), message: `multi-column layout ${d.property}`, field: d.property });
    if (d.property === 'float' && /^(left|right)$/i.test(d.resolved)) found.push({ ...at(d), message: 'floated block breaks the single column', field: d.property });
    if (d.property === 'grid-template-columns' && !gridTarget) found.push({ ...at(d), message: 'grid columns outside definition lists and tables', field: d.property });
  }
  return found;
}

export function narrowFit({ doc }, rule) {
  return declarationsOf(doc)
    .filter((d) => ['width', 'min-width'].includes(d.property) && px(d.resolved) > rule.patterns.minViewport)
    .filter((d) => !d.targets.every((t) => TABLE_PARTS.has(t.type) || ['svg', 'img', 'pre', 'code'].includes(t.type)))
    .map((d) => ({ ...at(d), message: `fixed ${d.property} ${d.value} does not fit a ${rule.patterns.minViewport}px screen`, field: d.property }));
}

export function neutralPalette({ doc }, rule) {
  const found = [];
  const textTargets = new Set(rule.patterns.textElements);
  for (const d of declarationsOf(doc)) {
    if (['background', 'background-color'].includes(d.property) && colors(d.resolved).some(isCream)) {
      found.push({ ...at(d), message: `warm off-white background ${d.value}`, field: d.property });
    }
    if (d.property === 'color' && d.targets.some((t) => textTargets.has(t.type)) && colors(d.resolved).some((c) => hsl(c).s > 0.2 && Math.abs(Math.max(...c) - Math.min(...c)) > 24)) {
      found.push({ ...at(d), message: `chromatic body text color ${d.value}`, field: d.property });
    }
  }
  return found;
}

export function emphasis({ doc, strongNames = [] }, rule) {
  const metric = new RegExp(rule.patterns.metric, 'u');
  return doc.strongs
    .filter((s) => s.context === 'body' && !metric.test(s.text) && !strongNames.includes(s.text))
    .map((s) => ({ ...at(s), message: `bold "${s.text}" is more than a key number and its unit`, field: 'strong' }));
}

export function weights({ doc }, rule) {
  const allowed = new Set(rule.patterns.boldElements);
  return declarationsOf(doc)
    .filter((d) => d.property === 'font-weight' && (/bold/i.test(d.resolved) || Number(d.resolved) >= 600))
    .filter((d) => !d.targets.every((t) => allowed.has(t.type)))
    .map((d) => ({ ...at(d), message: `bold weight ${d.value} outside headings, table headers and labels`, field: d.property }));
}

export function gridLines({ doc }) {
  const found = [];
  const decls = declarationsOf(doc).filter((d) => /^border(-|$)/.test(d.property) && !isNone(d.resolved.split(/\s+/)[0]) && !/\bnone\b/.test(d.resolved));
  const bordered = (types) => decls.some((d) => d.targets.some((t) => types.includes(t.type)));
  for (const block of doc.blocks) {
    if (block.type === 'table' && !bordered(['th', 'td'])) found.push({ ...at(block), message: 'table cells need row and column borders', field: 'border' });
    if (block.type === 'dl' && !bordered(['dt', 'dd'])) found.push({ ...at(block), message: 'definition list needs row and column borders', field: 'border' });
  }
  return found;
}

export function decoration({ doc }, rule) {
  const found = [];
  const tokens = profile.tokens.themes;
  const decls = declarationsOf(doc);
  const firstTitle = doc.blocks.findIndex((b) => b.type === 'heading' && b.depth === 1);
  for (const block of doc.blocks.slice(0, Math.max(firstTitle, 0))) {
    found.push({ ...at(block), message: 'content before the H1 title (label or badge)', field: 'title' });
  }
  const byRule = new Map();
  for (const d of decls) {
    if (!byRule.has(d.rule)) byRule.set(d.rule, []);
    byRule.get(d.rule).push(d);
  }
  for (const [cssRule, list] of byRule) {
    const targets = list[0].targets;
    const theme = list[0].theme;
    if (targets.some((t) => t.pseudoElement)) {
      for (const d of list) {
        const decorative = (d.property === 'content' && !/^(none|normal|""|'')$/.test(d.resolved.trim())) || /^(background|border)/.test(d.property);
        if (decorative) found.push({ ...at(d), message: `decorative pseudo-element ${d.property} in ${cssRule.selector}`, field: d.property });
      }
    }
    const sides = (side) => list.filter((d) => d.property === `border-${side}` || d.property.startsWith(`border-${side}-`));
    const left = [...sides('left'), ...sides('inline-start')];
    const all = list.filter((d) => /^border(-width|-color|-style)?$/.test(d.property));
    const others = [...sides('right'), ...sides('top'), ...sides('bottom'), ...sides('inline-end')];
    const gridLine = targets.every((t) => GRID_CELLS.has(t.type)) && left.every((d) => colors(d.resolved).every((c) => sameColor(c, parseColor(tokens[theme].rule))));
    if (left.some((d) => !isNone(d.resolved)) && !gridLine) {
      const leftWidth = left.map((d) => px(d.resolved)).find((v) => v !== null);
      const otherWidth = [...all, ...others].map((d) => px(d.resolved)).find((v) => v !== null);
      if ((!all.length && !others.length) || (leftWidth !== null && otherWidth !== null && leftWidth > otherWidth)) {
        found.push({ ...at(left[0]), message: `left accent border in ${cssRule.selector ?? 'style attribute'}`, field: left[0].property });
      }
    }
    const blockTarget = targets.some((t) => !['html', 'body', ...TABLE_PARTS].includes(t.type));
    for (const d of list.filter((x) => ['background', 'background-color'].includes(x.property))) {
      const allowed = [tokens[theme].background, ...(targets.every((t) => t.type === 'code') ? [tokens[theme].codeBackground] : [])].map(parseColor);
      const own = colors(d.resolved);
      if (blockTarget && own.length && !own.every((c) => allowed.some((a) => sameColor(c, a)))) {
        found.push({ ...at(d), message: `background box ${d.value} in ${cssRule.selector ?? 'style attribute'}`, field: d.property });
      }
    }
  }
  const number = new RegExp(rule.patterns.kpiText, 'u');
  for (const element of doc.elements) {
    if (/^(h[1-6]|t[dhr]|table|strong|b|html|body|svg|text)$/.test(element.tag)) continue;
    const text = element.node.childNodes?.map((n) => n.value ?? '').join('').trim() ?? '';
    if (!text || !number.test(text)) continue;
    const styles = stylesOf(doc, element, decls);
    const boxed = styles.some((d) => /^(border|background)/.test(d.property) && !isNone(d.resolved));
    const large = styles.some((d) => d.property === 'font-size' && (px(d.resolved) >= 24 || /(\d*\.?\d+)(r?em)/.test(d.resolved) && Number(/(\d*\.?\d+)r?em/.exec(d.resolved)[1]) >= 1.5));
    if (boxed && large) found.push({ ...at(element), message: `KPI-style number tile "${text}"`, field: element.tag });
  }
  return found;
}

export function effects({ doc }) {
  const found = [];
  for (const d of declarationsOf(doc)) {
    if (/gradient\(/i.test(d.resolved)) found.push({ ...at(d), message: `gradient in ${d.property}`, field: d.property });
    else if (['box-shadow', 'text-shadow'].includes(d.property) && !isNone(d.resolved)) found.push({ ...at(d), message: `${d.property} decoration`, field: d.property });
    else if (d.property === 'filter' && /drop-shadow|blur/i.test(d.resolved)) found.push({ ...at(d), message: 'glow or shadow filter', field: d.property });
    else if (/^(animation|transition)/.test(d.property) && !isNone(d.resolved)) found.push({ ...at(d), message: `${d.property} effect`, field: d.property });
  }
  for (const r of doc.rules.filter((x) => /^@keyframes/.test(x.selector ?? ''))) found.push({ ...at(r), message: 'keyframe animation', field: 'animation' });
  return found;
}

export function scripts({ doc }) {
  return doc.outOfScope.map((o) => ({ ...at(o), message: `${o.what}: not allowed, out of scope and not executed`, field: 'html' }));
}

export function chartStructure({ doc }, rule) {
  const allowed = new Set(rule.patterns.svgElements);
  const found = [];
  for (const svg of doc.svgs) {
    const bad = doc.elements.filter((e) => e.ancestors.includes(svg) && !allowed.has(e.tag));
    if (svg.attrs.role !== 'img' || bad.length) {
      found.push({ ...at(svg), message: `SVG is not a renderer chart${bad.length ? ` (${[...new Set(bad.map((e) => e.tag))].join(', ')})` : ' (role="img" missing)'}`, field: 'svg' });
    }
  }
  return found;
}
