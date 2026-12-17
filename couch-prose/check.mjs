#!/usr/bin/env node
import { readFileSync } from 'node:fs';
import { proseRules } from './load.mjs';

const USAGE = 'usage: check.mjs [--outline] (--rules | <file> | -)';
const MASKS = [/^(`{3,}|~{3,})[^\n]*\n[\s\S]*?(?:^\1[^\n]*$|$(?![\s\S]))/gmu, /`[^`\n]+`/gu, /^>.*$/gmu, /https?:\/\/[^\s)]+/gu, /"[^"\n]+"|“[^”\n]+”/gu];
const POLITE_END = /(?:입니다|합니다|이에요|예요|해요)(?=[.]?$)/u;
const MIN_REPEAT = 10;

function sentences(text) {
  const masked = MASKS.reduce((out, mask) => out.replace(mask, (found) => found.replace(/[^\n]/g, '￼')), text.normalize('NFC').replace(/\r\n?/g, '\n'));
  return masked.split('\n').flatMap((line, index) => {
    const body = line.replace(/^\s*(?:#{1,6}|[-*+]|\d+[.)])\s+/u, '');
    return body
      .split(/(?<=[.!?])\s+/u)
      .map((sentence) => ({ line: index + 1, text: sentence.trim() }))
      .filter((sentence) => sentence.text);
  });
}

function check(text, rules) {
  const found = [];
  const seen = new Map();
  for (const sentence of sentences(text)) {
    const forms = [sentence.text, sentence.text.replace(POLITE_END, '')];
    for (const rule of rules) {
      const match = rule.patterns.flatMap(({ re }) => forms.map((form) => new RegExp(re, 'u').exec(form))).find(Boolean);
      if (match) found.push({ line: sentence.line, id: rule.id, message: `"${match[0].trim()}"`, purpose: rule.purpose });
    }
    if (sentence.text.length < MIN_REPEAT || !/[\p{L}\p{N}]/u.test(sentence.text)) continue;
    if (seen.has(sentence.text)) found.push({ line: sentence.line, id: 'PROSE-008', message: `${seen.get(sentence.text)}번째 줄과 같은 문장` });
    else seen.set(sentence.text, sentence.line);
  }
  return found;
}

function run(argv) {
  const flags = argv.filter((arg) => arg.startsWith('--'));
  const files = argv.filter((arg) => !arg.startsWith('--'));
  const listing = flags.includes('--rules');
  const unknown = flags.some((flag) => !['--outline', '--rules'].includes(flag));
  if (unknown || files.length !== (listing ? 0 : 1)) throw new Error(USAGE);

  const outline = flags.includes('--outline');
  const rules = proseRules().filter((rule) => rule.scope === 'common' || outline);
  if (listing) {
    console.log(rules.map((rule) => `${rule.id} ${rule.purpose}\n  나쁨: ${rule.bad}\n  좋음: ${rule.good}`).join('\n'));
    return 0;
  }
  const [file] = files;
  const found = check(readFileSync(file === '-' ? 0 : file, 'utf8'), rules);
  for (const { line, id, message } of found) console.log(`${id} ${file}:${line} ${message}`);
  const purposes = new Map(found.filter((hit) => hit.purpose).map((hit) => [hit.id, hit.purpose]));
  for (const [id, purpose] of purposes) console.log(`  ${id} ${purpose}`);
  console.log(found.length ? `check: FOUND ${found.length}` : 'check: ok');
  return found.length ? 1 : 0;
}

try {
  process.exitCode = run(process.argv.slice(2));
} catch (error) {
  console.error(error.message);
  process.exitCode = 2;
}
