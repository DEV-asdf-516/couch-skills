import { relative, sep } from 'node:path';
import { chartLabels } from './chart.mjs';
import { diagramsOf, flowMermaid } from './diagram.mjs';
import { imagesOf } from './media.mjs';
import { ACTION_EXTRA, effectLabel, reportOutline, sentenceSegments, splitCommand, summaryText } from './render-html.mjs';
import { isStepList, splitLabel, stripStep } from './report.mjs';

const backticks = (text, minimum) => '`'.repeat(Math.max(minimum, ...[...text.matchAll(/`+/g)].map(m => m[0].length + 1)));
const escape = (text) => text.replace(/[\\`*_[\]<>|#]/g, '\\$&');

function codeSpan(text, inCell) {
  const delimiter = backticks(text, 1);
  const pad = /^`|`$|^ .* $/.test(text) ? ' ' : '';
  return delimiter + pad + (inCell ? text.replaceAll('|', '\\|') : text) + pad + delimiter;
}

function inline(text, report, { bold = true, inCell = false } = {}) {
  return sentenceSegments(text, report)
    .map((s) => {
      if (s.kind === 'metric' || s.kind === 'calculation') return bold && s.key ? `**${escape(s.text)}**` : escape(s.text);
      if (s.kind === 'entity') {
        const shown = s.code ? codeSpan(s.text, inCell) : escape(s.text);
        return bold && s.strong ? `**${shown}**` : shown;
      }
      if (s.kind === 'link') return `[${escape(s.text)}](<${s.href.replace(/[<>]/g, encodeURIComponent)}>)`;
      if (s.kind === 'quote') return `“${escape(s.text).replace(/\r\n?|\n/g, '<br>')}”`;
      return escape(s.text);
    })
    .join('');
}

function itemText(text, report) {
  const { label, body } = splitLabel(text);
  const { text: lead, command } = splitCommand(body, report);
  const shown = label === null ? inline(lead, report) : `**${inline(label, report, { bold: false })}**: ${inline(lead, report)}`.trimEnd();
  return { shown, command };
}

function itemLines(items = [], report, tail = '') {
  const steps = isStepList(items);
  return items
    .map((item, n) => {
      const { shown, command } = itemText(steps ? stripStep(item) : item, report);
      const marker = steps ? `${n + 1}. ` : '- ';
      const pad = ' '.repeat(2 + marker.length);
      const delimiter = command === null ? '' : backticks(command, 3);
      const fence = command === null ? '' : '\n\n' + [delimiter, ...command.split(/\r?\n/), delimiter].map(line => pad + line).join('\n') + '\n';
      return `\n  ${marker}${shown}${n === items.length - 1 ? tail : ''}${fence}`;
    })
    .join('');
}

const link = (home) => `[${escape(`${home.number}. ${home.sub.title}`)}](#${home.anchor})`;
const lines = (first, rest, indent) => [first, ...rest].join(`\\\n${indent}`);

function table(header, rows) {
  return [`| ${header.join(' | ')} |`, `| ${header.map(() => '---').join(' | ')} |`, ...rows.map((row) => `| ${row.join(' | ')} |`)].join('\n');
}

function actionBlock(action, report) {
  const extra = ACTION_EXTRA.filter(([key]) => action[key] !== undefined).map(([key, label]) => inline(`${label}: ${action[key]}`, report));
  const out = [`- 조치: ${lines(inline(action.do, report), extra, '  ')}${itemLines(action.items, report)}`];
  if (action.effect) out.push(`- ${effectLabel(action)}: ${inline(action.effect.sentence, report)}`);
  if (action.conditions?.length) out.push(['- 산정 조건:', ...action.conditions.map((c) => `  - ${inline(c, report)}`)].join('\n'));
  if (action.status) out.push(`- 현황: ${inline(action.status, report)}`);
  return out.join('\n');
}

function mermaidBlock(diagram) {
  const source = diagram.source.replace(/\s+$/, '');
  const titled = diagram.hideTitle || /^\s*---/.test(source) ? source : ['---', `title: ${JSON.stringify(diagram.title.replace(/\s+/g, ' ').trim())}`, '---', source].join('\n');
  const fence = backticks(titled, 3);
  return `${fence}mermaid\n${titled}\n${fence}`;
}

export function renderMarkdown(report, profile, media = {}) {
  const { sections, homes, sources } = reportOutline(report);
  const find = (collection, id) => report[collection].find((item) => item.id === id);
  const out = [`# ${escape(report.document.name)}`];
  if (report.document.meta.length) out.push(report.document.meta.map((m) => escape(`${m.label}: ${m.value}`)).join(' · '));
  if (report.summaryRefs.length) out.push('### 요약', report.summaryRefs.map((item) => `- ${inline(summaryText(item, report), report)}`).join('\n'));
  if (report.recommendationRefs.length) out.push(
    '### 권장 조치안',
    report.recommendationRefs
      .map((id, i) => {
        const action = find('actions', id);
        const indent = ' '.repeat(`${i + 1}. `.length);
        return `${i + 1}. ${lines(`${escape(action.title)} → 상세: ${link(homes.get(id))}`, [`${effectLabel(action)}: ${inline(action.effect.sentence, report)}`], indent)}`;
      })
      .join('\n'),
  );
  for (const { section, number, anchor, subsections } of sections) {
    out.push(`<a id="${anchor}"></a>\n## ${escape(`${number}. ${section.title}`)}`);
    for (const home of subsections) {
      const { sub } = home;
      out.push(`<a id="${home.anchor}"></a>\n### ${escape(`${home.number}. ${sub.title}`)}`);
      const drawings = (sub.diagramRefs ?? []).map((id) => {
        const diagram = diagramsOf(report).find((d) => d.id === id);
        return diagram.kind === 'mermaid' ? mermaidBlock(diagram) : flowMermaid(diagram, report);
      });
      if (sub.diagramsFirst) out.push(...drawings);
      for (const paragraph of sub.paragraphs ?? []) out.push(lines(inline(paragraph[0], report), paragraph.slice(1).map((text) => inline(text, report)), ''));
      const findings = (sub.findingRefs ?? []).map((id) => {
        const f = find('findings', id);
        const target = homes.get(f.actionRefs[0]);
        const claim = inline(f.claim, report);
        const chip = !target || target === home ? '' : ` → 대응: ${link(target)}`;
        const below = f.actionAfterItems && f.items?.length;
        const items = itemLines(f.items, report, below ? chip : '');
        return `- ${lines(below ? claim : `${claim}${chip}`, f.conditions.map((c) => inline(c, report)), '  ')}${items}`;
      });
      if (findings.length) out.push(findings.join('\n'));
      for (const id of sub.tableRefs ?? []) {
        const t = find('tables', id);
        out.push(table(t.columns.map((c) => escape(c.label)), t.rows.map((row) => row.cells.map((cell) => inline(cell, report, { bold: false, inCell: true })))));
      }
      for (const id of sub.chartRefs ?? []) {
        const chart = find('charts', id);
        const rows = chartLabels(chart, report).map((row) => [escape(row.name), escape(row.value)]);
        out.push(table([escape(chart.title), '값'], rows));
      }
      if (!sub.diagramsFirst) out.push(...drawings);
      for (const id of sub.imageRefs ?? []) {
        const image = imagesOf(report).find((img) => img.id === id);
        const loaded = media.images?.get(id);
        const target = loaded && media.outDir ? relative(media.outDir, loaded.file).split(sep).join('/') : image.file;
        out.push(`![${escape(image.alt)}](<${target.replace(/[<>]/g, encodeURIComponent)}> "${image.title.replace(/["\\]/g, '\\$&')}")`);
      }
      if (sub.actionRef !== undefined) out.push(actionBlock(find('actions', sub.actionRef), report));
    }
  }
  if (report.sources.length && !report.document.hideSources) {
    out.push(`<a id="${sources.anchor}"></a>\n## ${sources.number}. 출처`);
    out.push(
      report.sources
        .map((s) => {
          const detail = [s.locator, s.version].filter(Boolean).join(', ');
          return `- [${escape(s.title)}](<${(s.url ?? s.file).replace(/[<>]/g, encodeURIComponent)}>)${detail ? `, ${escape(detail)}` : ''}`;
        })
        .join('\n'),
    );
  }
  return `${out.join('\n\n')}\n`;
}
