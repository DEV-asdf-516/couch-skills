#!/usr/bin/env node
import { readFileSync, writeFileSync } from 'node:fs';
import { fileURLToPath } from 'node:url';
import { loadRules, ruleBlock } from './lib/rules.mjs';

const args = process.argv.slice(2);
const check = args.includes('--check');
const target = args.find((a) => !a.startsWith('--')) ?? fileURLToPath(new URL('../references/rules.md', import.meta.url));

const { version, principles, rules } = await loadRules();
const sorted = [...rules].sort((a, b) => (a.id < b.id ? -1 : 1));
const doc = [
  `# couch-report rules ${version}`,
  '',
  'Generated from rules/rules.json, rules/groups/*.json and ../couch-prose/rules.json by scripts/rules-doc.mjs. Do not edit by hand.',
  'Report examples apply JSON pointers to rules/example-report.json. A null value deletes a field and "-" appends to an array.',
  '',
  '## Principles',
  '',
  ...principles.map((p) => `- ${p.id}: ${p.name}. ${p.description}`),
  '',
  ...sorted.map((rule) => `${ruleBlock(rule, principles)}\n`),
].join('\n');

if (!check) {
  writeFileSync(target, doc);
} else {
  let current = null;
  try {
    current = readFileSync(target, 'utf8');
  } catch {}
  if (current !== doc) {
    console.log(`rules-doc: ${target} differs from its rule sources; run node scripts/rules-doc.mjs`);
    process.exitCode = 1;
  }
}
