#!/usr/bin/env node
import { readFileSync, rmSync, writeFileSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { pathToFileURL } from 'node:url';
import { scratch } from './bench-runtime.mjs';
import { handoverRows, proseRows, proseText, reportRows, reviewRows } from './bench-skills.mjs';
import { TOSS_SCENARIOS, tossRow } from './bench-toss.mjs';

export { FIELD_BYTES, TOSS_SCENARIOS } from './bench-toss.mjs';

const USAGE = 'usage: node tools/token-audit/bench.mjs --base <dir> --head <dir> [--handover-base <bin> --handover-head <bin>] [--toss-base <bin> --toss-head <bin>] [--repeat <N>] [--json]';

const EXPECTED_STATUS = {
  'couch-report fix-loop-30': 1, 'couch-report fix-loop-150': 1, 'couch-report render-text': 0,
  'couch-prose rules': 0, 'couch-prose check-0': 0, 'couch-prose check-5': 1, 'couch-prose check-40': 1,
  'couch-review plan-112': 0, 'couch-review first-publish': 0, 'couch-handover list-200': 0,
};

export function runBench({ base, head, handoverBase, handoverHead, tossBase, tossHead }) {
  const t = { cleanup: [] };
  try {
    const trees = { base: resolve(base), head: resolve(head) };
    const fixture = JSON.parse(readFileSync(join(trees.head, 'couch-report/tests/fixtures/perf.json'), 'utf8'));
    const proseDir = scratch(t, 'bench-prose-');
    const proseFiles = [0, 5, 40].map((hits) => {
      const file = join(proseDir, `text-${String(hits).padStart(2, '0')}.md`);
      writeFileSync(file, proseText(hits));
      return [hits, file];
    });
    const rows = [];
    for (const [label, tree] of Object.entries(trees)) rows.push(...reportRows(t, tree, label, fixture));
    for (const [label, tree] of Object.entries(trees)) rows.push(...proseRows(t, tree, label, proseFiles));
    for (const [label, tree] of Object.entries(trees)) rows.push(...reviewRows(t, tree, label));
    if (handoverBase && handoverHead) rows.push(...handoverRows(t, { base: resolve(handoverBase), head: resolve(handoverHead) }));
    else rows.push(...['base', 'head'].map((tree) => ({ skill: 'couch-handover', scenario: 'list-200', tree, skipped: '--handover-base and --handover-head were not given' })));
    for (const scenario of TOSS_SCENARIOS) {
      for (const [label, bin] of Object.entries({ base: tossBase, head: tossHead })) {
        if (!tossBase || !tossHead) {
          rows.push({ skill: 'couch-toss', scenario, tree: label, skipped: '--toss-base and --toss-head were not given' });
          continue;
        }
        const first = tossRow(t, resolve(bin), label, scenario);
        rows.push(first.ledgerReads > 0 ? { ...first, read: 'cat' } : first);
        if (first.ledgerReads > 0) rows.push(tossRow(t, resolve(bin), label, scenario, 'grep'));
      }
    }
    for (const row of rows) {
      const expected = EXPECTED_STATUS[`${row.skill} ${row.scenario}`];
      if (expected !== undefined && !row.skipped && !row.failed && row.status !== expected) row.failed = `exit ${row.status}, expected ${expected}`;
    }
    for (const row of rows.filter((candidate) => candidate.skill === 'couch-toss' && !candidate.skipped && !candidate.failed)) {
      row.result = row.derived ? row.outcome : `${row.outcome} rounds ${row.verifyRounds} resolved ${row.resolved}`;
    }
    for (const row of rows) {
      const group = rows.filter((other) => other.skill === row.skill && other.scenario === row.scenario && other.result !== undefined);
      if (row.result === undefined || group.length < 2) continue;
      row.same = group.every((other) => other.result === row.result);
      if (row.shown) {
        const base = group.find((other) => other.tree === 'base')?.shown ?? [];
        row.same &&= row.shown.length > 0 && row.shown.every((id, index) => base[index] === id);
      }
    }
    for (const row of rows) {
      delete row.shown;
      delete row.stdout;
    }
    return rows;
  } finally {
    for (const dir of t.cleanup) rmSync(dir, { recursive: true, force: true });
  }
}

const COLUMNS = ['skill', 'scenario', 'tree', 'read', 'calls', 'inBytes', 'bytes', 'lines', 'carried', 'ledgerReads', 'ledgerBytes', 'dueBytes', 'status', 'outcome', 'same', 'ms'];

function formatMarkdown(rows) {
  const cell = (value) => (value === undefined || value === null ? '-' : String(value));
  const lines = rows.map((row) => {
    const child = row.childArgs === undefined ? '' : `child args ${row.childArgs}, ${row.childArgBytes} bytes; ${row.childNote}`;
    const note = row.skipped ?? row.failed ?? (row.derived ? 'derived from the printed action; the rotation itself is not driven' : child);
    return `| ${[...COLUMNS.map((key) => row[key]), note || undefined].map(cell).join(' | ')} |`;
  });
  const header = [...COLUMNS, 'note'];
  return [`| ${header.join(' | ')} |`, `|${header.map(() => '---').join('|')}|`, ...lines, ''].join('\n');
}

const OPTIONS = { '--base': 'base', '--head': 'head', '--handover-base': 'handoverBase', '--handover-head': 'handoverHead', '--toss-base': 'tossBase', '--toss-head': 'tossHead', '--repeat': 'repeat' };

export function repeatBench(options, times) {
  const runs = Array.from({ length: times }, () => runBench(options));
  const key = (row) => [row.skill, row.scenario, row.tree, row.read ?? ''].join('|');
  return runs[0].map((row) => {
    if (row.ms === undefined) return row;
    const samples = runs.map((rows) => rows.find((other) => key(other) === key(row))?.ms).filter((ms) => ms !== undefined).sort((a, b) => a - b);
    const stable = runs.every((rows) => rows.find((other) => key(other) === key(row))?.bytes === row.bytes);
    return { ...row, ms: samples[Math.floor(samples.length / 2)], samples: samples.length, stable };
  });
}

function parseOptions(argv) {
  const options = { json: false };
  for (let index = 0; index < argv.length; index++) {
    if (argv[index] === '--json') {
      options.json = true;
      continue;
    }
    const name = OPTIONS[argv[index]];
    if (!name || argv[index + 1] === undefined) return null;
    options[name] = argv[++index];
  }
  if (options.repeat !== undefined && !/^[1-9]\d*$/.test(options.repeat)) return null;
  return options.base && options.head ? options : null;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const options = parseOptions(process.argv.slice(2));
  if (!options) {
    process.stderr.write(`${USAGE}\n`);
    process.exit(2);
  }
  let rows;
  try {
    rows = repeatBench(options, Number(options.repeat ?? 1));
  } catch (error) {
    const code = typeof error?.code === 'string' && /^E[A-Z0-9]+$/.test(error.code) ? error.code : 'unknown';
    process.stderr.write(`bench: run failed (${code})\n`);
    process.exit(1);
  }
  process.stdout.write(options.json ? `${JSON.stringify(rows, null, 2)}\n` : formatMarkdown(rows));
}
