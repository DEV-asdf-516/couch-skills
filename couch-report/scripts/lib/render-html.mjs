import { readFileSync } from 'node:fs';
import { chartSvg, escapeXml } from './chart.mjs';
import { reportCommentsScript } from './comments.mjs';
import { diagramsOf, flowSvg } from './diagram.mjs';
import { imagesOf } from './media.mjs';
import { svgDataUri } from './mermaid.mjs';
import { evaluateCalculation } from './data.mjs';
import { emphasis as documentEmphasis } from './design.mjs';
import { fontFaceCss } from './fonts.mjs';
import { isStepList, parseSentence, projectSentence, splitLabel, stripStep } from './report.mjs';

const asset = (name) => readFileSync(new URL(`../../assets/${name}`, import.meta.url), 'utf8');
const { version } = JSON.parse(readFileSync(new URL('../../package.json', import.meta.url), 'utf8'));

export const ACTION_EXTRA = [
  ['target', '확인 대상'],
  ['obtains', '얻는 정보'],
  ['decides', '결정 사항'],
  ['when', '적용 조건'],
  ['then', '실행'],
];

export const effectLabel = (action) => (action.effect.kind === 'money' ? '예상 절감' : '예상 효과');

export function reportOutline(report) {
  const homes = new Map();
  const sections = report.sections.map((section, i) => ({
    section,
    number: `${i + 1}`,
    anchor: `s${i + 1}`,
    subsections: section.subsections.map((sub, j) => {
      const home = { sub, number: `${i + 1}-${j + 1}`, anchor: `s${i + 1}-${j + 1}` };
      if (sub.actionRef !== undefined) homes.set(sub.actionRef, home);
      return home;
    }),
  }));
  const sourcesNumber = `${report.sections.length + 1}`;
  return { sections, homes, sources: { number: sourcesNumber, anchor: `s${sourcesNumber}` } };
}

export function sentenceSegments(text, report) {
  const shown = (id) => evaluateCalculation(report, id).shown;
  const byId = (collection, id) => report[collection].find((item) => item.id === id);
  return projectSentence(parseSentence(text), report, shown).map((segment) => {
    switch (segment.kind) {
      case 'metric':
        return { ...segment, key: byId('metrics', segment.id).key === true };
      case 'calculation':
        return { ...segment, key: byId('calculations', segment.id).key === true };
      case 'entity':
        return { ...segment, code: byId('entities', segment.id).kind !== 'name', strong: byId('entities', segment.id).strong === true };
      case 'link': {
        const source = byId('sources', segment.id);
        return { ...segment, href: source.url ?? source.file };
      }
      case 'quote':
        return { ...segment, text: byId('quotes', segment.id).text };
      default:
        return segment;
    }
  });
}

export function splitCommand(text, report) {
  const match = /^([\s\S]*?)\s*\{e:([A-Za-z0-9_.-]+)\}$/.exec(text);
  const entity = match && report.entities.find((e) => e.id === match[2]);
  return entity?.kind === 'command' ? { text: match[1], command: entity.text } : { text, command: null };
}

export function summaryText(item, report) {
  if (item.summary !== undefined) return item.summary;
  const finding = report.findings.find((f) => f.id === item.ref);
  if (finding) return finding.claim;
  const metric = report.metrics.find((m) => m.id === item.ref);
  return `{e:${metric.subject}} {m:${metric.id}}`;
}

export function emphasis(context, rule) {
  if (context.doc) return documentEmphasis(context, rule);
  const { report } = context;
  const metric = new RegExp(rule.patterns.metric, 'u');
  const found = [];
  report.metrics.forEach((m, i) => {
    if (m.key && !metric.test(m.raw.trim())) {
      found.push({ pointer: `/metrics/${i}/raw`, message: `key metric ${m.id} "${m.raw}" is more than a number and its unit`, field: 'key' });
    }
  });
  if (report.metrics.length + report.calculations.length && ![...report.metrics, ...report.calculations].some((x) => x.key)) {
    found.push({ pointer: '/metrics', message: 'no metric or calculation is marked key; mark the values the reader must see first', field: 'key' });
  }
  return found;
}

const esc = escapeXml;

function inline(text, report, { bold = true } = {}) {
  return sentenceSegments(text, report)
    .map((s) => {
      if (s.kind === 'metric' || s.kind === 'calculation') return bold && s.key ? `<strong>${esc(s.text)}</strong>` : esc(s.text);
      if (s.kind === 'entity') {
        const shown = s.code ? `<code>${esc(s.text)}</code>` : esc(s.text);
        return bold && s.strong ? `<b>${shown}</b>` : shown;
      }
      if (s.kind === 'link') return `<a href="${esc(s.href)}">${esc(s.text)}</a>`;
      if (s.kind === 'quote') return `<q>${esc(s.text)}</q>`;
      return esc(s.text);
    })
    .join('');
}

const jump = (label, home) => `<span class="jump"><span>${label}</span><a href="#${home.anchor}">${esc(`${home.number}. ${home.sub.title}`)}</a></span>`;
const list = (items, at = () => '', tag = 'ul') => (items.length ? `<${tag}>${items.map((item, i) => `<li${at(i)}>${item}</li>`).join('')}</${tag}>` : '');
function withCommand(text, report, options) {
  const { text: lead, command } = splitCommand(text, report);
  return `${inline(lead, report, options)}${command === null ? '' : `<pre><code>${esc(command)}</code></pre>`}`;
}

function itemText(text, report) {
  const { label, body } = splitLabel(text);
  return label === null ? withCommand(body, report) : `<b>${inline(label, report, { bold: false })}</b>: ${withCommand(body, report)}`;
}

function itemList(items = [], report, tail = '') {
  const steps = isStepList(items);
  const shown = items.map((item, i) => itemText(steps ? stripStep(item) : item, report) + (i === items.length - 1 ? tail : ''));
  return list(shown, undefined, steps ? 'ol' : 'ul');
}
const captionOf = ({ title, hideTitle }, tag) => (hideTitle ? '' : `<${tag}>${esc(title)}</${tag}>`);

function table(t, report, mark) {
  const head = t.columns.map((c) => `<th>${esc(c.label)}</th>`).join('');
  const prose = t.columns.some((c) => c.kind === 'text');
  const cellClass = { metric: ' class="num"', text: ' class="text"', label: prose ? ' class="label"' : '' };
  const rows = t.rows.map(
    (row) => `<tr${mark(`tables/${t.id}/rows/${row.id}`)}>${row.cells.map((cell, k) => `<td${cellClass[t.columns[k]?.kind] ?? ''}>${withCommand(cell, report, { bold: false })}</td>`).join('')}</tr>`,
  );
  return `<div class="table-wrap"${mark(`tables/${t.id}`)}><table>${captionOf(t, 'caption')}<thead><tr>${head}</tr></thead><tbody>${rows.join('')}</tbody></table></div>`;
}

function actionList(action, report, mark) {
  const lines = [action.do, ...ACTION_EXTRA.filter(([key]) => action[key] !== undefined).map(([key, label]) => `${label}: ${action[key]}`)];
  const fields = [
    ['do', '조치', lines.map((line) => inline(line, report)).join('<br>') + itemList(action.items, report)],
    ...(action.effect ? [['effect', effectLabel(action), inline(action.effect.sentence, report)]] : []),
    ...(action.conditions?.length ? [['conditions', '산정 조건', list(action.conditions.map((c) => inline(c, report)))]] : []),
    ...(action.status ? [['status', '현황', inline(action.status, report)]] : []),
  ];
  return `<dl>${fields.map(([field, label, value]) => `<dt>${label}</dt><dd${mark(`actions/${action.id}/${field}`)}>${value}</dd>`).join('')}</dl>`;
}

function mermaidPicture(diagram, report, media) {
  const svgs = media.mermaid?.get(diagram.id);
  if (!svgs) throw new Error(`mermaid diagram ${diagram.id} was not rendered`);
  const alt = esc(diagram.title);
  if (report.document.output.theme === 'dark') return `<img class="diagram" src="${svgDataUri(svgs.dark)}" alt="${alt}">`;
  return `<picture><source media="(prefers-color-scheme: dark)" srcset="${svgDataUri(svgs.dark)}"><img class="diagram" src="${svgDataUri(svgs.light)}" alt="${alt}"></picture>`;
}

function body(report, profile, mark, media) {
  const { sections, homes, sources } = reportOutline(report);
  const find = (collection, id) => report[collection].find((item) => item.id === id);
  const out = [`<h1${mark('document/name')}>${esc(report.document.name)}</h1>`];
  if (report.document.meta.length) out.push(`<p class="meta"${mark('document/meta')}>${report.document.meta.map((m) => esc(`${m.label}: ${m.value}`)).join(' · ')}</p>`);
  if (report.summaryRefs.length) out.push('<h3>요약</h3>', list(report.summaryRefs.map((item) => inline(summaryText(item, report), report)), (i) => mark(`summaryRefs/${report.summaryRefs[i].ref}`)));
  if (report.recommendationRefs.length) out.push(
    '<h3>권장 조치안</h3>',
    `<ol>${report.recommendationRefs
      .map((id) => {
        const action = find('actions', id);
        return `<li${mark(`recommendationRefs/${id}`)}>${esc(action.title)}<br>${effectLabel(action)}: ${inline(action.effect.sentence, report)}<br>${jump('상세', homes.get(id))}</li>`;
      })
      .join('')}</ol>`,
  );
  for (const { section, number, anchor, subsections } of sections) {
    out.push(`<h2 id="${anchor}"${mark(`sections/${section.id}`)}>${esc(`${number}. ${section.title}`)}</h2>`);
    for (const home of subsections) {
      const { sub } = home;
      out.push(`<h3 id="${home.anchor}"${mark(`subsections/${sub.id}`)}>${esc(`${home.number}. ${sub.title}`)}</h3>`);
      const figures = (sub.diagramRefs ?? []).map((id) => {
        const diagram = diagramsOf(report).find((d) => d.id === id);
        const drawing = diagram.kind === 'mermaid' ? mermaidPicture(diagram, report, media) : flowSvg(diagram, report, profile);
        return `<figure${mark(`diagrams/${id}`)}>${captionOf(diagram, 'figcaption')}${drawing}</figure>`;
      });
      if (sub.diagramsFirst) out.push(...figures);
      (sub.paragraphs ?? []).forEach((paragraph, k) => out.push(`<p${mark(`subsections/${sub.id}/paragraphs/${k}`)}>${paragraph.map((text) => inline(text, report)).join('<br>')}</p>`));
      const findings = (sub.findingRefs ?? []).map((id) => {
        const f = find('findings', id);
        const target = homes.get(f.actionRefs[0]);
        const lines = [f.claim, ...f.conditions].map((text) => inline(text, report));
        const chip = target && target !== home ? `<br>${jump('조치', target)}` : '';
        const below = f.actionAfterItems && f.items?.length;
        return lines.join('<br>') + (below ? '' : chip) + itemList(f.items, report, below ? chip : '');
      });
      out.push(list(findings, (i) => mark(`findings/${sub.findingRefs[i]}`)));
      for (const id of sub.tableRefs ?? []) out.push(table(find('tables', id), report, mark));
      for (const id of sub.chartRefs ?? []) {
        const chart = find('charts', id);
        out.push(`<figure${mark(`charts/${id}`)}><figcaption>${esc(chart.title)}</figcaption>${chartSvg(chart, report, profile)}</figure>`);
      }
      if (!sub.diagramsFirst) out.push(...figures);
      for (const id of sub.imageRefs ?? []) {
        const image = imagesOf(report).find((img) => img.id === id);
        const loaded = media.images?.get(id);
        if (!loaded) throw new Error(`image ${id} was not loaded`);
        out.push(`<figure${mark(`images/${id}`)}><figcaption>${esc(image.title)}</figcaption><img src="${loaded.uri}" alt="${esc(image.alt)}"></figure>`);
      }
      if (sub.actionRef !== undefined) out.push(actionList(find('actions', sub.actionRef), report, mark));
    }
  }
  if (report.sources.length && !report.document.hideSources) {
    out.push(`<h2 id="${sources.anchor}">${sources.number}. 출처</h2>`);
    out.push(
      list(
        report.sources.map((s) => {
          const detail = [s.locator, s.version].filter(Boolean).join(', ');
          return `<a href="${esc(s.url ?? s.file)}">${esc(s.title)}</a>${detail ? `, ${esc(detail)}` : ''}`;
        }),
        (i) => mark(`sources/${report.sources[i].id}`),
      ),
    );
  }
  return out.filter(Boolean).join('\n');
}

function tokenCss(profile, dark) {
  const { size, space, themes, chart } = profile.tokens;
  const colors = (theme) => `--bg: ${theme.background}; --ink: ${theme.ink}; --muted: ${theme.muted}; --rule: ${theme.rule}; --code-bg: ${theme.codeBackground};`;
  const root = [
    `:root { ${colors(themes.light)}`,
    `--max-width: ${space.maxWidth}; --side-padding: ${space.sidePadding}; --block-space: ${space.block}; --section-space: ${space.section}; --cell-padding: ${space.cell};`,
    `--size-body: ${size.body}; --line-height: ${size.lineHeight}; --size-h1: ${size.h1}; --size-h2: ${size.h2}; --size-h3: ${size.h3}; --size-meta: ${size.meta}; --size-key: ${size.key}; --key-weight: ${size.keyWeight};`,
    `--chart-max-width: ${chart.maxDisplayWidth}; }`,
  ].join('\n');
  if (!dark) return root;
  return `${root}\n:root[data-theme="dark"] { ${colors(themes.dark)} }\n@media (prefers-color-scheme: dark) { :root:not([data-theme="light"]) { ${colors(themes.dark)} } }`;
}

export function renderHtml(report, profile, media = {}) {
  const { name, lang, output } = report.document;
  const artifact = output.target === 'artifact';
  const markup = body(report, profile, artifact ? (anchor) => ` data-c="${esc(anchor)}"` : () => '', media);
  const fill = {
    lang,
    theme: output.theme === 'dark' ? ' data-theme="dark"' : '',
    generator: `couch-report ${version}`,
    search: artifact ? `<meta name="claude:search" content="${esc(`${name}. couch-report 보고서`)}">\n` : '',
    title: esc(name),
    fonts: fontFaceCss(`${name}\n${markup}`, profile.tokens.font.weights).css,
    tokens: tokenCss(profile, output.theme === 'dark' || artifact),
    css: asset('report.css').trimEnd(),
    body: markup,
    comments: artifact ? `\n<script>${reportCommentsScript()}</script>` : '',
  };
  return asset('template.html').replace(/\{\{(\w+)\}\}/g, (_, key) => fill[key]);
}
