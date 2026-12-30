import { createHash } from 'node:crypto';
import { existsSync, readdirSync, readFileSync } from 'node:fs';
import { dirname, join, relative, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import Ajv2020 from 'ajv/dist/2020.js';
import { SHARED_COMMENTS, commentFiles } from './comments.mjs';
import { imagesOf, loadMedia } from './media.mjs';
import { printPdf } from './render-pdf.mjs';
import { renderHtml } from './render-html.mjs';
import { renderMarkdown } from './render-md.mjs';
import { openReport } from './report.mjs';
import { loadRules, SHARED_PROSE } from './rules.mjs';
import { readBaseline, workspacePaths, writeJsonAtomic } from './workspace.mjs';

const PACKAGE = fileURLToPath(new URL('../../', import.meta.url));
const PACKAGE_DIRS = ['scripts', 'hooks', 'rules', 'schemas', 'assets'];
const FONT_DIR = join(PACKAGE, 'node_modules/@fontsource/noto-sans-kr');
const { name, version } = JSON.parse(readFileSync(join(PACKAGE, 'package.json'), 'utf8'));
const RENDER = { html: renderHtml, md: renderMarkdown };
let validateRecord;

export const sha256 = (data) => createHash('sha256').update(data).digest('hex');
const hashFile = (path) => sha256(readFileSync(path));
export const outputBase = (report) => report.document.name.replace(/[\\/:*?"<>|\u0000-\u001f]/g, '-').trim();

function walk(dir) {
  return readdirSync(dir, { withFileTypes: true }).flatMap((entry) => (entry.isDirectory() ? walk(join(dir, entry.name)) : [join(dir, entry.name)]));
}

function fingerprint(paths, report) {
  const inputs = {
    'workspace:report.json': hashFile(paths.report),
    'workspace:.couch-report/baseline.json': hashFile(paths.baseline),
  };
  for (const source of report.sources) {
    const local = source.snapshot ?? (source.sha256 === undefined ? undefined : source.file);
    if (local === undefined) continue;
    const path = resolve(paths.dir, local);
    inputs[`source:${source.id}`] = existsSync(path) ? hashFile(path) : 'missing';
  }
  for (const image of imagesOf(report)) {
    const path = resolve(paths.dir, image.file);
    inputs[`image:${image.id}`] = existsSync(path) ? hashFile(path) : 'missing';
  }
  const packageFiles = [
    ...PACKAGE_DIRS.map((dir) => join(PACKAGE, dir)).filter(existsSync).flatMap(walk),
    ...['rules.json', 'load.mjs'].map((file) => join(SHARED_PROSE, file)),
    ...(report.document.output.target === 'artifact' ? commentFiles.map((file) => join(SHARED_COMMENTS, file)) : []),
    join(PACKAGE, 'package.json'),
    join(PACKAGE, 'package-lock.json'),
    ...['400.css', '700.css', 'LICENSE'].map((file) => join(FONT_DIR, file)),
    ...readdirSync(join(FONT_DIR, 'files'))
      .filter((file) => /-(400|700)-normal\.woff2$/.test(file))
      .map((file) => join(FONT_DIR, 'files', file)),
  ];
  for (const file of packageFiles.sort()) inputs[`package:${relative(PACKAGE, file)}`] = hashFile(file);
  return inputs;
}

export async function writeRecord(reportPath, { report, outputs, executed, render, states }) {
  const paths = workspacePaths(reportPath);
  const { profile } = await loadRules();
  writeJsonAtomic(paths.record, {
    version: 1,
    package: { name, version },
    profile: profile.id,
    baseline: { sha256: hashFile(paths.baseline), reselected: readBaseline(reportPath).reselected },
    inputs: fingerprint(paths, report),
    outputs: outputs.map((o) => ({ path: relative(paths.dir, o.file), format: o.format, sha256: sha256(o.source) })),
    executed: [...executed].sort(),
    styleExceptions: report.directives.filter((d) => d.kind === 'preserve').map((d) => ({ directive: d.id, refs: d.refs, rules: d.rules })),
    render,
    states,
  });
}

export async function verifyExport(workspaceDir) {
  const paths = workspacePaths(join(workspaceDir, 'report.json'));
  const invalid = (reason) => ({ valid: false, reasons: [reason], outputs: [] });
  if (!existsSync(paths.record)) return invalid('no integrity record; run export');
  let record;
  try {
    record = JSON.parse(readFileSync(paths.record, 'utf8'));
  } catch {
    return invalid('integrity record is not valid JSON');
  }
  validateRecord ??= new Ajv2020({ strict: true }).compile(JSON.parse(readFileSync(join(PACKAGE, 'schemas/record.schema.json'), 'utf8')));
  if (!validateRecord(record)) return invalid(`integrity record does not match its schema: ${validateRecord.errors[0].instancePath} ${validateRecord.errors[0].message}`);
  const reasons = [];
  const { report, diagnostics } = openReport(paths.report);
  const baseline = readBaseline(paths.report);
  if (diagnostics.length || baseline.ruleId) return invalid('report.json or baseline.json can no longer be read');
  const outputs = record.outputs.map((o) => ({ ...o, file: join(paths.out, `${outputBase(report)}.${o.format}`) }));
  const current = fingerprint(paths, report);
  for (const key of new Set([...Object.keys(record.inputs), ...Object.keys(current)])) {
    if (record.inputs[key] !== current[key]) reasons.push(`${key} changed since export`);
  }
  if (record.baseline.sha256 !== hashFile(paths.baseline) || record.baseline.reselected !== baseline.reselected) reasons.push('baseline changed since export');
  const { profile } = await loadRules();
  const formats = report.document.output.formats;
  if (record.profile !== profile.id || record.package.version !== version) reasons.push('profile or package version changed since export');
  if (outputs.map((o) => o.format).join() !== formats.join()) reasons.push('output formats changed since export');
  // Stale workspaces must fail before loading media or starting Chromium.
  if (reasons.length) return { valid: false, reasons, outputs: [] };
  const media = await loadMedia(report, paths.report);
  if (media.problems.length) reasons.push(`media can no longer be loaded: ${media.problems[0].message}`);
  let printHtml;
  for (const output of outputs) {
    if (output.path !== relative(paths.dir, output.file)) {
      reasons.push(`recorded output path ${output.path} is not ${relative(paths.dir, output.file)}`);
      continue;
    }
    if (!existsSync(output.file)) {
      reasons.push(`${output.path} is missing`);
      continue;
    }
    if (hashFile(output.file) !== output.sha256) {
      reasons.push(`${output.path} was edited after export`);
      continue;
    }
    if (media.problems.length) continue;
    const options = { ...media, outDir: dirname(output.file) };
    let fresh;
    if (output.format === 'pdf') {
      printHtml = renderHtml(report, profile, options);
      try {
        fresh = await printPdf(printHtml);
      } catch (error) {
        reasons.push('PDF print incomplete: ' + error.message.split('\n')[0]);
        continue;
      }
    } else {
      fresh = RENDER[output.format](report, profile, options);
    }
    if (sha256(fresh) !== output.sha256) reasons.push(`${output.path} differs from a fresh render`);
  }
  if (record.executed.join() !== [...profile.required].sort().join()) reasons.push('executed rules differ from the required rules');
  if ((formats.includes('html') || formats.includes('pdf')) && record.states.renderCheck !== 'PASS') reasons.push('render check did not pass');
  return { valid: reasons.length === 0, reasons, outputs: outputs.map((o) => o.file), printHtml };
}
