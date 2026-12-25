#!/usr/bin/env node
import { readFileSync } from 'node:fs';
import { proseRules } from './load.mjs';
import { check } from './analyze.mjs';

const USAGE = 'usage: check.mjs [--outline] (--rules | <file> | -)';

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
