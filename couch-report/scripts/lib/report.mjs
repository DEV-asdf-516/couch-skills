import { readFileSync } from 'node:fs';
import Ajv2020 from 'ajv/dist/2020.js';
import { diagnostic } from './diagnostics.mjs';
import { escapeKey, loadReport } from './report/json.mjs';
import { parseSentence, sentenceFields } from './report/sentences.mjs';

export { loadReport } from './report/json.mjs';
export { STEP_MARKER, isStepList, parseSentence, projectSentence, sentenceFields, splitLabel, stripStep } from './report/sentences.mjs';
export { protectedFacts, referenceGraph } from './report/references.mjs';

const schema = JSON.parse(readFileSync(new URL('../../schemas/report.schema.json', import.meta.url), 'utf8'));
let validator;

export function validateReport(report, locate, file) {
  validator ??= new Ajv2020({ allErrors: true, strict: true, strictRequired: false }).compile(schema);
  if (!validator(report)) {
    const seen = new Set();
    const diagnostics = [];
    for (const error of validator.errors) {
      let pointer = error.instancePath;
      let field = null;
      let message = `schema: ${error.message}`;
      if (error.keyword === 'additionalProperties') {
        field = error.params.additionalProperty;
        pointer += `/${escapeKey(field)}`;
        message = `schema: unknown attribute "${field}"`;
      } else if (error.keyword === 'required') {
        field = error.params.missingProperty;
        message = `schema: missing "${field}"`;
      }
      if (/^\/sources\/\d+$/.test(pointer) &&
          (error.keyword === 'anyOf' || (error.keyword === 'required' && ['file', 'url'].includes(field)))) {
        message = 'schema: source needs either "file" or "url". A locator only identifies a position within the source';
        field = 'source';
      }
      const key = `${pointer} ${message}`;
      if (seen.has(key)) continue;
      seen.add(key);
      diagnostics.push(diagnostic('INPUT', file, { ...locate(pointer), astPath: pointer, message, field }));
    }
    return diagnostics;
  }
  const diagnostics = [];
  for (const { pointer, text } of sentenceFields(report)) {
    try {
      parseSentence(text);
    } catch (error) {
      diagnostics.push(diagnostic('INPUT', file, { ...locate(pointer), astPath: pointer, message: error.message }));
    }
  }
  return diagnostics;
}

export function openReport(file) {
  let loaded;
  try {
    loaded = loadReport(file);
  } catch (error) {
    const at = error.line === undefined ? { line: 0, column: 0 } : { line: error.line, column: error.column };
    return { diagnostics: [diagnostic('INPUT', file, { ...at, message: error.message })] };
  }
  return { ...loaded, diagnostics: validateReport(loaded.report, loaded.locate, file) };
}
