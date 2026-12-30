import { appendFileSync, existsSync, mkdirSync, readFileSync, unlinkSync } from 'node:fs';
import { dirname, join } from 'node:path';
import { isDeepStrictEqual } from 'node:util';
import { documentKind, parseDocument } from './document.mjs';
import { fixReport, setAt } from './fix.mjs';
import { outputBase, sha256, verifyExport, writeRecord } from './integrity.mjs';
import { loadMedia } from './media.mjs';
import { printPdf } from './render-pdf.mjs';
import { renderCheck } from './render-check.mjs';
import { renderHtml } from './render-html.mjs';
import { renderMarkdown } from './render-md.mjs';
import { openReport, protectedFacts, referenceGraph } from './report.mjs';
import { diagnostic, loadRules, makeResult, runChecks } from './rules.mjs';
import { readBaseline, workspacePaths, writeFileAtomic, writeJsonAtomic } from './workspace.mjs';

const TOKEN = /\{\s*([mcelqMCELQ])\s*:\s*([A-Za-z0-9_.-]+)\s*\}/g;
const NEGATION = /않|없|못|아니|아닌|불가|미확인/g;

const mediaDiagnostics = (problems, reportPath) =>
  problems.map((p) => diagnostic('INPUT', reportPath, { astPath: p.pointer, message: p.message, field: p.field }));

const staticState = (diagnostics) =>
  diagnostics.some((d) => d.ruleId === 'INPUT') ? 'INCOMPLETE' : diagnostics.length ? 'FAIL' : 'PASS';

export async function lintReport(reportPath) {
  const baseline = readBaseline(reportPath);
  if (baseline.ruleId) return makeResult('lint', [baseline], { states: { staticCheck: 'INCOMPLETE' } });
  const { report, locate, diagnostics } = openReport(reportPath);
  if (diagnostics.length) return makeResult('lint', diagnostics, { states: { staticCheck: 'INCOMPLETE' } });
  const context = { kind: 'report', file: reportPath, report, locate, baseline, graph: referenceGraph(report) };
  const { diagnostics: found, executed } = await runChecks(context, 'static');
  return { ...makeResult('lint', found, { states: { staticCheck: staticState(found) }, directives: report.directives.length }), executed };
}

function signature(value) {
  const text = [value].flat().join('\n');
  const prose = text.replace(TOKEN, ' ');
  return {
    tokens: [...text.matchAll(TOKEN)].map((m) => `${m[1].toLowerCase()}:${m[2]}`),
    numbers: prose.match(/\p{Nd}+(?:[.,·:]\p{Nd}+)*/gu) ?? [],
    negations: prose.match(NEGATION)?.length ?? 0,
    compact: prose.replace(/[\s,·]/gu, ''),
  };
}

export async function fixFile(reportPath) {
  const baseline = readBaseline(reportPath);
  if (baseline.ruleId) return makeResult('fix', [baseline], { states: { staticCheck: 'INCOMPLETE' } });
  const { report, diagnostics } = openReport(reportPath);
  const blocking = report ? diagnostics.filter((d) => d.message.startsWith('schema:')) : diagnostics;
  if (blocking.length) return makeResult('fix', blocking, { states: { staticCheck: 'INCOMPLETE' } });
  const { report: fixed, applied } = fixReport(report);
  const facts = protectedFacts(report);
  const changesFacts = (edit) => {
    const alone = structuredClone(report);
    setAt(alone, edit.pointer, edit.after);
    return !isDeepStrictEqual(protectedFacts(alone), facts);
  };
  const unsafe = applied.filter((edit) => !isDeepStrictEqual(signature(edit.basis), signature(edit.after)) || changesFacts(edit));
  for (const edit of unsafe) setAt(fixed, edit.pointer, edit.before);
  if (applied.length > unsafe.length) writeJsonAtomic(reportPath, fixed);
  const result = await lintReport(reportPath);
  const kept = applied.filter((edit) => !unsafe.includes(edit));
  return {
    ...makeResult('fix', result.diagnostics, { states: result.states, directives: result.directives }),
    applied: kept.map((edit) => edit.pointer),
    reverted: unsafe.map((edit) => edit.pointer),
  };
}

export async function auditFile(path) {
  const kind = documentKind(path);
  if (kind !== 'markdown' && kind !== 'html') {
    return makeResult('audit', [diagnostic('INPUT', path, { message: 'unsupported input; audit takes a .md or .html file' })]);
  }
  const doc = parseDocument(path, readFileSync(path, 'utf8'));
  const { diagnostics } = await runChecks({ kind, file: path, doc }, 'static');
  const states = { staticCheck: staticState(diagnostics) };
  if (kind === 'markdown') return makeResult('audit', diagnostics, { states });
  const notice = diagnostic('INPUT', path, { message: 'design is not passed by audit; rebuild from report.json and run check', severity: 'warning' });
  return makeResult('audit', [...diagnostics, notice], { states: { ...states, renderCheck: 'INCOMPLETE' } });
}

const RENDERERS = { html: { render: renderHtml, kind: 'html' }, md: { render: renderMarkdown, kind: 'markdown' } };

const summaryWaived = (report) => !report.summaryRefs.length && report.directives.some((d) => d.kind === 'preserve' && d.rules.includes('STRUCT-003'));

const strongNames = (report) => report.entities.filter((e) => e.strong).map((e) => e.text);

// Render order may differ from declaration order. Markdown also renders a
// chart as a table. Heading text alone cannot identify a column's rules.
function renderedTables(report, kind) {
  const byId = new Map(report.tables.map(table => [table.id, table]));
  return report.sections.flatMap(section => section.subsections.flatMap(sub => [
    ...(sub.tableRefs ?? []).map(id => byId.get(id)),
    ...(kind === 'markdown' ? (sub.chartRefs ?? []).map(() => null) : []),
  ]));
}

function waivedActions(report) {
  const waived = new Set(report.directives.filter((d) => d.kind === 'preserve' && d.rules.includes('STRUCT-009')).flatMap((d) => d.refs));
  const placed = report.sections.flatMap((s) => s.subsections).filter((sub) => sub.actionRef !== undefined);
  return placed.map((sub) => waived.has(sub.actionRef));
}

export async function buildReport(reportPath) {
  const lint = await lintReport(reportPath);
  if (lint.status !== 'ok') return { ...makeResult('build', lint.diagnostics, { states: lint.states, directives: lint.directives }), outputs: [] };
  const { report } = openReport(reportPath);
  const { profile } = await loadRules();
  const base = outputBase(report);
  const media = await loadMedia(report, reportPath);
  if (media.problems.length) return { ...makeResult('build', mediaDiagnostics(media.problems, reportPath), { states: { staticCheck: 'INCOMPLETE' }, directives: lint.directives }), outputs: [] };
  const outputs = [];
  const diagnostics = [];
  const formats = report.document.output.formats;
  for (const format of new Set(formats.map(f => f === 'pdf' ? 'html' : f))) {
    const { render, kind } = RENDERERS[format];
    const file = join(workspacePaths(reportPath).build, `${base}.${format}`);
    const source = render(report, profile, { ...media, outDir: dirname(file) });
    if (formats.includes(format)) {
      writeFileAtomic(file, source);
      outputs.push(file);
    }
    const { diagnostics: found } = await runChecks({ kind, file, doc: parseDocument(file, source), tables: renderedTables(report, kind), waivedActions: waivedActions(report), summaryWaived: summaryWaived(report), strongNames: strongNames(report) }, 'static');
    diagnostics.push(...found);
    if (format === 'html' && formats.includes('pdf') && !found.length) {
      const pdf = join(dirname(file), base + '.pdf');
      try {
        writeFileAtomic(pdf, await printPdf(source));
        outputs.push(pdf);
      } catch (error) {
        diagnostics.push(printError(pdf, error));
      }
    }
  }
  return { ...makeResult('build', diagnostics, { states: { staticCheck: staticState(diagnostics) }, directives: lint.directives }), outputs };
}

const printError = (file, error) => diagnostic('INPUT', file, { message: 'PDF print incomplete: ' + error.message.split('\n')[0], field: 'render' });
const renderThemes = (report) => (report.document.output.theme === 'dark' || report.document.output.target === 'artifact' ? ['light', 'dark'] : ['light']);

export function renderDiagnostics(result, file) {
  return result.items.map((item) =>
    diagnostic(item.ruleId, file, { message: item.ruleId === 'INPUT' ? item.message : `${item.viewport}px ${item.theme}: ${item.message}`, field: 'render' }),
  );
}

export async function exportReport(reportPath) {
  const lint = await lintReport(reportPath);
  const directives = lint.directives;
  if (lint.status !== 'ok') return makeResult('export', lint.diagnostics, { states: lint.states, directives });
  const { report } = openReport(reportPath);
  const { profile } = await loadRules();
  const paths = workspacePaths(reportPath);
  const base = outputBase(report);
  const executed = new Set(lint.executed);
  const media = await loadMedia(report, reportPath);
  if (media.problems.length) return makeResult('export', mediaDiagnostics(media.problems, reportPath), { states: { staticCheck: 'INCOMPLETE' }, directives });
  const diagnostics = [];
  const rendered = {};
  const formats = report.document.output.formats;
  for (const [format, { render, kind }] of Object.entries(RENDERERS)) {
    // HTML covers the full design rules. A Markdown rendering is checked
    // only when the user requested that representation.
    if (format === 'md' && !formats.includes('md')) continue;
    const file = join(paths.out, `${base}.${format}`);
    const source = render(report, profile, { ...media, outDir: dirname(file) });
    const checked = await runChecks({ kind, file, doc: parseDocument(file, source), tables: renderedTables(report, kind), waivedActions: waivedActions(report), summaryWaived: summaryWaived(report), strongNames: strongNames(report) }, 'static');
    diagnostics.push(...checked.diagnostics);
    for (const id of checked.executed) executed.add(id);
    rendered[format] = { format, kind, file, source };
  }
  if (diagnostics.length) return makeResult('export', diagnostics, { states: { staticCheck: staticState(diagnostics) }, directives });
  if ([...executed].sort().join() !== [...profile.required].sort().join()) {
    return makeResult('export', [diagnostic('INPUT', reportPath, { message: 'not every required rule was executed; no record written' })], { states: { staticCheck: 'INCOMPLETE' }, directives });
  }
  mkdirSync(paths.out, { recursive: true });
  const states = { staticCheck: 'PASS' };
  let render = null;
  if (formats.includes('html') || formats.includes('pdf')) {
    const html = rendered.html;
    const result = await renderCheck(html.file, { themes: renderThemes(report), source: html.source });
    states.renderCheck = result.status;
    render = result.browser;
    if (result.status !== 'PASS') return makeResult('export', renderDiagnostics(result, html.file), { states, directives });
  }
  if (formats.includes('pdf')) {
    const file = join(paths.out, base + '.pdf');
    try {
      const source = await printPdf(rendered.html.source);
      rendered.pdf = { file, source, format: 'pdf' };
    } catch (error) {
      return makeResult('export', [printError(file, error)], { states: { ...states, renderCheck: 'INCOMPLETE' }, directives });
    }
  }
  const outputs = formats.map(format => rendered[format]);
  for (const output of outputs) writeFileAtomic(output.file, output.source);
  const mismatched = outputs.filter((o) => sha256(readFileSync(o.file)) !== sha256(o.source));
  if (mismatched.length) {
    for (const output of mismatched) unlinkSync(output.file);
    const found = mismatched.map((o) => diagnostic('INPUT', o.file, { message: 'output integrity: re-read bytes differ from the rendered bytes; output removed, no record written' }));
    return makeResult('export', found, { states: { ...states, outputIntegrity: 'FAIL' }, directives });
  }
  states.outputIntegrity = 'PASS';
  await writeRecord(reportPath, { report, outputs, executed, render, states });
  appendFileSync(paths.log, `${JSON.stringify({ at: new Date().toISOString(), command: 'export', outputs: outputs.map((o) => o.file) })}\n`);
  return { ...makeResult('export', [], { states, directives }), outputs: outputs.map(o => o.file) };
}

export async function checkReport(reportPath) {
  const lint = await lintReport(reportPath);
  const directives = lint.directives;
  if (lint.status === 'error') return makeResult('check', lint.diagnostics, { states: lint.states, directives });
  const paths = workspacePaths(reportPath);
  const { report } = openReport(reportPath);
  const verified = await verifyExport(paths.dir);
  const diagnostics = [...lint.diagnostics, ...verified.reasons.map((reason) => diagnostic('INPUT', paths.record, { message: `output integrity: ${reason}`, field: 'outputIntegrity' }))];
  const states = { ...lint.states, outputIntegrity: verified.valid ? 'PASS' : 'FAIL' };
  const html = verified.outputs.find((file) => file.endsWith('.html') && existsSync(file));
  if (verified.valid && (html || verified.printHtml)) {
    const result = await renderCheck(html, { themes: renderThemes(report), source: html ? undefined : verified.printHtml });
    states.renderCheck = result.status;
    diagnostics.push(...renderDiagnostics(result, html));
  }
  return makeResult('check', diagnostics, { states, directives });
}
