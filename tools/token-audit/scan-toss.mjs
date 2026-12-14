#!/usr/bin/env node
import { readdirSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';

const USAGE = 'usage: node tools/token-audit/scan-toss.mjs [--root <dir>] [--since <iso>] [--until <iso>] [--json]';
const AGENT_PROJECT_MARK = 'couch-toss-workflows';
const TOKEN_FIELDS = ['input_tokens', 'output_tokens', 'cache_creation_input_tokens', 'cache_read_input_tokens'];
const VERIFY_RESULT = /^\s*\{"action":"VERIFY_FINDINGS"/;
const VERIFY_PROMPT = /Action: \{"action":"VERIFY_FINDINGS"/;
const TOSS_RUN = /couch-toss"?\s+run\s/;
const LEDGER = /findings\.toon/;
const TOSS_RESOLVE = /couch-toss"?\s+resolve\s/;
const FULL_SESSION_ATTACHMENTS = ['output_style_instructions', 'hook_success', 'hook_additional_context'];
const INDEXES = [1, 2, 3, 5, 10];

function listFiles(root) {
  const files = [];
  for (const project of readdirSync(root, { withFileTypes: true })) {
    if (!project.isDirectory()) continue;
    for (const entry of readdirSync(join(root, project.name), { withFileTypes: true })) {
      if (entry.isFile() && entry.name.endsWith('.jsonl')) files.push({ project: project.name, path: join(root, project.name, entry.name) });
    }
  }
  return files.sort((a, b) => a.path.localeCompare(b.path));
}

function readEntries(path) {
  const seen = new Set();
  const entries = [];
  for (const line of readFileSync(path, 'utf8').split('\n')) {
    if (!line.trim()) continue;
    let entry;
    try {
      entry = JSON.parse(line);
    } catch {
      continue;
    }
    if (entry.uuid && seen.has(entry.uuid)) continue;
    if (entry.uuid) seen.add(entry.uuid);
    entries.push(entry);
  }
  return entries;
}

const blocks = (entry) => (Array.isArray(entry.message?.content) ? entry.message.content : []);
const textOf = (content) => (typeof content === 'string' ? content : Array.isArray(content) ? content.map((part) => (part?.type === 'text' ? part.text : '')).join(' ') : '');
const within = (time, since, until) => Boolean(time) && (!since || time >= since) && (!until || time < until);
const tokens = (usage) => Object.fromEntries(TOKEN_FIELDS.map((field) => [field, usage?.[field] ?? 0]));
const total = (usage) => usage.input_tokens + usage.cache_creation_input_tokens + usage.cache_read_input_tokens;

function requests(entries) {
  const byId = new Map();
  for (const entry of entries) {
    if (entry.type !== 'assistant' || !entry.message?.usage) continue;
    const id = entry.requestId ?? entry.message.id ?? entry.uuid;
    const usage = tokens(entry.message.usage);
    const known = byId.get(id);
    if (!known) {
      byId.set(id, { id, time: entry.timestamp, usage, tools: [] });
    } else {
      for (const field of TOKEN_FIELDS) known.usage[field] = Math.max(known.usage[field], usage[field]);
    }
    for (const block of blocks(entry)) if (block.type === 'tool_use') byId.get(id).tools.push(block);
  }
  return [...byId.values()];
}

function percentile(values, fraction) {
  if (values.length === 0) return null;
  const sorted = [...values].sort((a, b) => a - b);
  return sorted[Math.min(sorted.length - 1, Math.max(0, Math.ceil(fraction * sorted.length) - 1))];
}

function agentSession(entries) {
  const kinds = new Set(entries.filter((entry) => entry.type === 'attachment').map((entry) => entry.attachment?.type));
  const mcpBytes = entries
    .filter((entry) => entry.type === 'attachment' && entry.attachment?.type === 'mcp_instructions_delta')
    .reduce((sum, entry) => sum + Buffer.byteLength(JSON.stringify(entry.attachment)), 0);
  const full = FULL_SESSION_ATTACHMENTS.some((kind) => kinds.has(kind));
  const list = requests(entries);
  const [first] = list;
  return {
    settings: full ? 'user' : 'isolated',
    firstCache: first.usage.cache_read_input_tokens === 0 ? 'cold' : 'warm',
    mcpInstructionBytes: mcpBytes,
    requests: list.length,
    first: { ...first.usage, total: total(first.usage) },
    sum: Object.fromEntries(TOKEN_FIELDS.map((field) => [field, list.reduce((sum, request) => sum + request.usage[field], 0)])),
    byIndex: Object.fromEntries(INDEXES.filter((index) => index <= list.length).map((index) => [index, total(list[index - 1].usage)])),
  };
}

function verifyCycles(entries) {
  const list = requests(entries);
  const requestOf = new Map();
  for (const request of list) for (const tool of request.tools) requestOf.set(tool.id, request);
  const uses = new Map();
  const cycles = [];
  let cycle = null;
  const close = () => {
    if (cycle) cycles.push(cycle);
    cycle = null;
  };
  const open = (time, text, source) => {
    close();
    cycle = { time, source, due: /"due":\[/.test(text), findings: (/"findings":\[([^\]]*)\]/.exec(text)?.[1] ?? '').split(',').filter(Boolean).length, actionBytes: Buffer.byteLength(text), ledgerReads: 0, ledgerReadsAlone: 0, ledgerBytes: 0, toolCalls: 0, requestIds: new Set() };
  };
  for (const entry of entries) {
    if (entry.type === 'user') {
      const content = entry.message?.content;
      const prompt = typeof content === 'string' ? content : textOf(content);
      if (!entry.isMeta && typeof prompt === 'string' && prompt.trim() && !blocks(entry).some((block) => block.type === 'tool_result')) {
        if (VERIFY_PROMPT.test(prompt)) {
          const action = /Action: (\{.*)/.exec(prompt)[1];
          open(entry.timestamp, action, 'prompt');
        } else close();
      }
      for (const block of blocks(entry)) {
        if (block.type !== 'tool_result') continue;
        const text = textOf(block.content);
        if (VERIFY_RESULT.test(text)) {
          open(entry.timestamp, text.trim(), 'tool');
          continue;
        }
        const use = uses.get(block.tool_use_id);
        if (!cycle || !use || !use.ledger) continue;
        cycle.ledgerReads += 1;
        cycle.ledgerBytes += Buffer.byteLength(text);
        if (requestOf.get(block.tool_use_id)?.tools.length === 1) cycle.ledgerReadsAlone += 1;
      }
    }
    if (entry.type !== 'assistant') continue;
    for (const block of blocks(entry)) {
      if (block.type !== 'tool_use') continue;
      const source = String(block.input?.command ?? block.input?.file_path ?? block.input?.pattern ?? '');
      if (cycle && TOSS_RUN.test(source)) close();
      uses.set(block.id, { ledger: LEDGER.test(source) && !TOSS_RESOLVE.test(source) });
      if (!cycle) continue;
      cycle.toolCalls += 1;
      const request = requestOf.get(block.id);
      if (request) cycle.requestIds.add(request.id);
    }
    if (cycle && entry.message?.usage) cycle.requestIds.add(entry.requestId ?? entry.message.id ?? entry.uuid);
  }
  close();
  const usageOf = new Map(list.map((request) => [request.id, request.usage]));
  return cycles.map(({ requestIds, ...rest }) => {
    const usages = [...requestIds].map((id) => usageOf.get(id)).filter(Boolean);
    const cacheRead = usages.reduce((sum, usage) => sum + usage.cache_read_input_tokens, 0);
    return { ...rest, requests: usages.length, cacheRead, cacheReadPerRequest: usages.length ? Math.round(cacheRead / usages.length) : 0, output: usages.reduce((sum, usage) => sum + usage.output_tokens, 0) };
  });
}

function group(rows, keyOf, measure) {
  const groups = new Map();
  for (const row of rows) {
    const key = keyOf(row);
    if (!groups.has(key)) groups.set(key, []);
    groups.get(key).push(row);
  }
  return [...groups.entries()].sort(([a], [b]) => a.localeCompare(b)).map(([key, list]) => ({ key, n: list.length, ...measure(list) }));
}

const p50 = (list, pick) => percentile(list.map(pick).filter((value) => value !== undefined && value !== null), 0.5);

export function scanToss({ root, since, until }) {
  const agents = [];
  const cycles = [];
  for (const file of listFiles(root)) {
    const entries = readEntries(file.path).filter((entry) => !entry.timestamp || within(entry.timestamp, since, until));
    if (!entries.some((entry) => entry.type === 'assistant' && entry.message?.usage)) continue;
    if (file.project.includes(AGENT_PROJECT_MARK)) agents.push(agentSession(entries));
    else cycles.push(...verifyCycles(entries));
  }
  const agentGroups = group(agents, (row) => `${row.settings} ${row.firstCache}`, (list) => ({
    requestsP50: p50(list, (row) => row.requests),
    firstTotalP50: p50(list, (row) => row.first.total),
    firstCreationP50: p50(list, (row) => row.first.cache_creation_input_tokens),
    firstReadP50: p50(list, (row) => row.first.cache_read_input_tokens),
    totalAtIndexP50: Object.fromEntries(INDEXES.map((index) => [index, p50(list, (row) => row.byIndex[index])])),
    mcpInstructionBytesP50: p50(list, (row) => row.mcpInstructionBytes),
  }));
  const cycleGroups = group(cycles, (row) => (row.due ? 'due' : 'no due'), (list) => ({
    fromPrompt: list.filter((row) => row.source === 'prompt').length,
    withLedgerRead: list.filter((row) => row.ledgerReads > 0).length,
    ledgerReads: list.reduce((sum, row) => sum + row.ledgerReads, 0),
    ledgerReadsAlone: list.reduce((sum, row) => sum + row.ledgerReadsAlone, 0),
    ledgerBytesP50: p50(list.filter((row) => row.ledgerReads > 0), (row) => row.ledgerBytes),
    actionBytesP50: p50(list, (row) => row.actionBytes),
    requestsP50: p50(list.filter((row) => row.requests > 0), (row) => row.requests),
    cacheReadPerRequestP50: p50(list.filter((row) => row.requests > 0), (row) => row.cacheReadPerRequest),
  }));
  return { agents: agentGroups, cycles: cycleGroups };
}

function table(header, rows) {
  return [`| ${header.join(' | ')} |`, `|${header.map(() => '---').join('|')}|`, ...rows.map((row) => `| ${row.map((cell) => (cell === null || cell === undefined ? '-' : String(cell))).join(' | ')} |`)].join('\n');
}

export function formatMarkdown(report) {
  return [
    '## Browser agent sessions (settings, cache state of the first request)',
    table(['group', 'sessions', 'requests p50', 'first total p50', 'first cache_creation p50', 'first cache_read p50', ...INDEXES.map((index) => `total at #${index} p50`), 'mcp instruction bytes p50'],
      report.agents.map((row) => [row.key, row.n, row.requestsP50, row.firstTotalP50, row.firstCreationP50, row.firstReadP50, ...INDEXES.map((index) => row.totalAtIndexP50[index]), row.mcpInstructionBytesP50])),
    '',
    '## VERIFY_FINDINGS turns of the main session',
    table(['action', 'turns', 'from a prompt', 'with a ledger read', 'ledger reads', 'reads alone in their request', 'ledger bytes p50', 'action bytes p50', 'requests p50', 'cache_read per request p50'],
      report.cycles.map((row) => [row.key, row.n, row.fromPrompt, row.withLedgerRead, row.ledgerReads, row.ledgerReadsAlone, row.ledgerBytesP50, row.actionBytesP50, row.requestsP50, row.cacheReadPerRequestP50])),
    '',
  ].join('\n');
}

function parseOptions(argv) {
  const options = { root: join(homedir(), '.claude', 'projects'), json: false };
  for (let index = 0; index < argv.length; index++) {
    const name = argv[index];
    if (name === '--json') {
      options.json = true;
      continue;
    }
    const value = argv[index + 1];
    if (!['--root', '--since', '--until'].includes(name) || value === undefined) return null;
    if (name !== '--root' && Number.isNaN(Date.parse(value))) return null;
    options[name.slice(2)] = name === '--root' ? value : new Date(value).toISOString();
    index += 1;
  }
  return options;
}

if (process.argv[1] && import.meta.url === pathToFileURL(process.argv[1]).href) {
  const options = parseOptions(process.argv.slice(2));
  if (!options) {
    process.stderr.write(`${USAGE}\n`);
    process.exit(2);
  }
  let report;
  try {
    report = scanToss(options);
  } catch (error) {
    const code = typeof error?.code === 'string' && /^E[A-Z0-9]+$/.test(error.code) ? error.code : 'unknown';
    process.stderr.write(`scan-toss: scan failed (${code})\n`);
    process.exit(1);
  }
  process.stdout.write(options.json ? `${JSON.stringify(report, null, 2)}\n` : formatMarkdown(report));
}
