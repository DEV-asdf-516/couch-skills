#!/usr/bin/env node
import { readdirSync, readFileSync } from 'node:fs';
import { homedir } from 'node:os';
import { basename, join, sep } from 'node:path';
import { pathToFileURL } from 'node:url';

const SKILLS = ['couch-review', 'couch-report', 'couch-prose', 'couch-handover', 'couch-toss'];
const SHARED = 'shared';
const UNATTRIBUTED = 'unattributed';
const MULTI_CALL = 'multi-call';
const TOKEN_FIELDS = ['input_tokens', 'output_tokens', 'cache_creation_input_tokens', 'cache_read_input_tokens'];
const DEFAULT_REPO_PATTERN = String.raw`[\\/]couch-skills(?:[-.][^\\/]*)?(?:[\\/]|$)`;
const AGENT_PROJECT_MARK = 'couch-toss-workflows';
const LOCAL_COMMAND_TAGS = ['<local-command-caveat>', '<local-command-stdout>', '<local-command-stderr>'];
const SAFE_NAME = /^[A-Za-z0-9_.:<>[\]-]{1,100}$/;
const SAFE_VERSION = /^\d+\.\d+\.\d+$/;
const INTERRUPTED = /^\[Request interrupted by user/;
const USAGE = 'usage: node tools/token-audit/scan-logs.mjs [--root <dir>] [--since <iso>] [--until <iso>] [--repo-pattern <regex>] [--json]';

const REPORT_COMMANDS = ['init', 'audit', 'freeze', 'lint', 'fix', 'build', 'check', 'export', 'install', 'uninstall', 'doctor', 'explain'];
const REVIEW_COMMANDS = ['plan', 'remap', 'build', 'ack', 'published', 'link'];
const TOSS_COMMANDS = ['setup', 'run', 'scope', 'check', 'resolve', 'turns', 'status', 'stop', 'allow', 'clip', 'hook'];
const NODE_SCRIPTS = [
  { skill: 'couch-report', script: /(?:^|\/)couch-report\/scripts\/(cli|lint|rules-doc)\.mjs$/, subcommand: reportSubcommand },
  { skill: 'couch-prose', script: /(?:^|\/)couch-prose\/check\.mjs$/, subcommand: (match, args) => (args.includes('--rules') ? 'rules' : 'check') },
  { skill: 'couch-review', script: /(?:^|\/)couch-review\/scripts\/(sync|build)\.mjs$/, subcommand: reviewSubcommand },
];
const BINARIES = {
  'couch-handover': { skill: 'couch-handover', subcommand: handoverSubcommand },
  'couch-toss': { skill: 'couch-toss', subcommand: (args) => (TOSS_COMMANDS.includes(args[0]) ? args[0] : null) },
};
const ASSIGNMENT = /^[A-Za-z_][A-Za-z0-9_]*=/;
const ALIAS_USE = /^\$(?:\{(\w+)\}|(\w+))$/;
const PREFIX_WORDS = new Set(['time', 'exec', 'command', 'nohup']);
const DURATION = /^\d+(?:\.\d+)?[smhd]?$/;
const DECLARATIONS = new Set(['export', 'readonly', 'local', 'declare', 'typeset']);

function reportSubcommand(match, args) {
  if (match[1] !== 'cli') return match[1];
  const command = args.find((word) => word !== '--json');
  return REPORT_COMMANDS.includes(command) ? command : 'other';
}

function reviewSubcommand(match, args) {
  if (match[1] === 'build') return 'page-build';
  return args.find((word) => REVIEW_COMMANDS.includes(word)) ?? 'other';
}

function handoverSubcommand(args) {
  const first = args[0];
  if (first === 'list') return 'list';
  return first === undefined || first.startsWith('--') ? 'export' : null;
}

// Splits a shell command into simple commands: quotes are removed (quotes[i] records the quote
// kind of words[i]), comments, heredoc bodies and redirections are dropped, and ; & | ( ) ` and
// newlines end a command.
function shellCommands(source) {
  const commands = [];
  const heredocs = [];
  let words = [];
  let quotes = [];
  let word = null;
  let quote = '';
  let dropNext = false;
  const flushWord = () => {
    if (word !== null && !dropNext) {
      words.push(word);
      quotes.push(quote);
    }
    if (word !== null) dropNext = false;
    word = null;
    quote = '';
  };
  const endCommand = () => {
    flushWord();
    if (words.length > 0) commands.push({ words, quotes });
    words = [];
    quotes = [];
    dropNext = false;
  };
  const beforeRedirect = () => {
    if (word !== null && quote === '' && /^\d+$/.test(word)) word = null;
    else flushWord();
  };
  for (let i = 0; i < source.length; i += 1) {
    const char = source[i];
    if (char === '\\') {
      if (source[i + 1] !== '\n') word = (word ?? '') + (source[i + 1] ?? '');
      i += 1;
    } else if (char === "'") {
      const close = source.indexOf("'", i + 1);
      const stop = close === -1 ? source.length : close;
      word = (word ?? '') + source.slice(i + 1, stop);
      quote = "'";
      i = stop;
    } else if (char === '"') {
      let text = '';
      let j = i + 1;
      for (; j < source.length && source[j] !== '"'; j += 1) {
        if (source[j] === '\\' && '"\\$`\n'.includes(source[j + 1] ?? 'x')) j += 1;
        text += source[j];
      }
      word = (word ?? '') + text;
      if (quote !== "'") quote = '"';
      i = j;
    } else if (char === '#' && word === null) {
      const newline = source.indexOf('\n', i);
      if (newline === -1) break;
      i = newline - 1;
    } else if (char === ' ' || char === '\t') flushWord();
    else if (char === '\n') {
      endCommand();
      for (const { delimiter, strip } of heredocs.splice(0)) {
        let position = i + 1;
        while (position < source.length) {
          let end = source.indexOf('\n', position);
          if (end === -1) end = source.length;
          const line = source.slice(position, end);
          position = end + 1;
          if ((strip ? line.replace(/^\t+/, '') : line) === delimiter) break;
        }
        i = position - 1;
      }
    } else if (char === '<' && source[i + 1] === '<' && source[i + 2] !== '<') {
      beforeRedirect();
      let j = i + 2;
      const strip = source[j] === '-';
      if (strip) j += 1;
      while (source[j] === ' ' || source[j] === '\t') j += 1;
      let delimiter = '';
      for (; j < source.length && !/[\s;&|()<>]/.test(source[j]); j += 1) {
        if (!/["'\\]/.test(source[j])) delimiter += source[j];
      }
      heredocs.push({ delimiter, strip });
      i = j - 1;
    } else if (char === '<' || char === '>' || (char === '&' && source[i + 1] === '>')) {
      beforeRedirect();
      let j = i;
      while ('<>&|'.includes(source[j] ?? 'x')) j += 1;
      dropNext = true;
      i = j - 1;
    } else if (';&|()`'.includes(char)) endCommand();
    else word = (word ?? '') + char;
  }
  endCommand();
  return commands;
}

// Index of the first word after leading assignments and the supported prefix words, or -1 when
// nothing follows or a prefix is used in a form outside the supported list.
function commandStart(words) {
  let i = 0;
  while (i < words.length) {
    const word = words[i];
    if (ASSIGNMENT.test(word) || PREFIX_WORDS.has(word)) i += 1;
    else if (word === 'env') {
      if (words[i + 1]?.startsWith('-')) return -1;
      i += 1;
    } else if (word === 'nice') {
      if (words[i + 1] !== '-n' || !/^-?\d+$/.test(words[i + 2] ?? '')) return -1;
      i += 3;
    } else if (word === 'timeout') {
      if (!DURATION.test(words[i + 1] ?? '')) return -1;
      i += 2;
    } else return i;
  }
  return -1;
}

function invocationOf(words) {
  const [executable, ...args] = words;
  const name = executable.split('/').pop();
  if (Object.hasOwn(BINARIES, name)) {
    const { skill, subcommand } = BINARIES[name];
    const found = subcommand(args);
    return found ? { skill, subcommand: found } : null;
  }
  if (name !== 'node' && name !== 'nodejs') return null;
  const at = args.findIndex((arg) => !arg.startsWith('-'));
  if (at === -1) return null;
  for (const { skill, script, subcommand } of NODE_SCRIPTS) {
    const match = script.exec(args[at]);
    if (match) return { skill, subcommand: subcommand(match, args.slice(at + 1)) };
  }
  return null;
}

export function cliCalls(command) {
  const calls = [];
  const aliases = new Map();
  for (const { words: simple, quotes } of shellCommands(command)) {
    if (DECLARATIONS.has(simple[0]) || simple.every((word) => ASSIGNMENT.test(word))) {
      for (const word of simple.filter((each) => ASSIGNMENT.test(each))) aliases.set(word.slice(0, word.indexOf('=')), word.slice(word.indexOf('=') + 1).split(/\s+/).filter(Boolean));
      continue;
    }
    const start = commandStart(simple);
    if (start === -1) continue;
    let words = simple.slice(start);
    const use = quotes[start] === "'" ? null : ALIAS_USE.exec(words[0]);
    const alias = use ? aliases.get(use[1] ?? use[2]) : undefined;
    if (alias && quotes[start] === '"') {
      const binary = alias.length === 1 && Object.hasOwn(BINARIES, alias[0].split('/').pop());
      if (!binary) continue;
      words = [alias[0], ...words.slice(1)];
    } else if (alias) {
      const expanded = [...alias, ...words.slice(1)];
      const at = commandStart(expanded);
      if (at === -1) continue;
      words = expanded.slice(at);
    }
    const shell = words[0].split('/').pop();
    const script = ['bash', 'sh', 'zsh'].includes(shell) ? words.findIndex((word) => /^-[a-z]*c[a-z]*$/.test(word)) : -1;
    if (script !== -1 && words[script + 1] !== undefined) {
      calls.push(...cliCalls(words[script + 1]));
      continue;
    }
    const call = invocationOf(words);
    if (call) calls.push(call);
  }
  return calls;
}

function skillName(value) {
  if (typeof value !== 'string') return null;
  const name = value.replace(/^\//, '').split(':').pop();
  return SKILLS.includes(name) ? name : null;
}

function safeName(value) {
  return typeof value === 'string' && SAFE_NAME.test(value) ? value : 'other';
}

function contentBlocks(message) {
  const content = message?.content;
  if (typeof content === 'string') return [{ type: 'text', text: content }];
  return Array.isArray(content) ? content : [];
}

function promptText(entry) {
  if (entry.type === 'attachment') {
    const attachment = entry.attachment;
    if (attachment?.type !== 'queued_command' || attachment.isMeta) return null;
    const human = attachment.origin ? attachment.origin.kind === 'human' : attachment.humanTurn === true;
    return human && typeof attachment.prompt === 'string' ? attachment.prompt : null;
  }
  if (entry.type !== 'user' || entry.isMeta || entry.isCompactSummary) return null;
  const blocks = contentBlocks(entry.message);
  if (blocks.length === 0 || blocks.some((block) => block.type === 'tool_result')) return null;
  const text = blocks.filter((block) => block.type === 'text').map((block) => block.text).join('\n');
  if (slashSkill(text)) return text;
  if (entry.origin) return entry.origin.kind === 'human' ? text : null;
  if (entry.turnOrigin) return entry.turnOrigin === 'human' ? text : null;
  const trimmed = text.trimStart();
  if (trimmed.startsWith('<command-name>') || LOCAL_COMMAND_TAGS.some((tag) => trimmed.startsWith(tag))) return null;
  return text;
}

function slashSkill(text) {
  const match = /<command-name>([^<]*)<\/command-name>/.exec(text);
  return match ? skillName(match[1].trim()) : null;
}

function resultBytes(block) {
  const content = block.content;
  if (typeof content === 'string') return Buffer.byteLength(content);
  if (!Array.isArray(content)) return 0;
  let bytes = 0;
  for (const inner of content) bytes += Buffer.byteLength(inner.type === 'text' ? String(inner.text ?? '') : JSON.stringify(inner));
  return bytes;
}

function timeOf(entry) {
  const time = Date.parse(entry.timestamp);
  return Number.isNaN(time) ? null : time;
}

function listFiles(root) {
  const mains = [];
  const subagents = [];
  for (const relative of readdirSync(root, { recursive: true }).map(String).sort()) {
    if (!relative.endsWith('.jsonl')) continue;
    const parts = relative.split(sep);
    if (parts.length === 2) mains.push({ path: join(root, relative), project: parts[0], session: basename(parts[1], '.jsonl') });
    else if (parts.length === 4 && parts[2] === 'subagents') subagents.push({ path: join(root, relative), project: parts[0], session: parts[1] });
  }
  return { mains, subagents };
}

function readEntries(path, stats) {
  const entries = [];
  for (const line of readFileSync(path, 'utf8').split('\n')) {
    if (!line.trim()) continue;
    try {
      entries.push(JSON.parse(line));
    } catch {
      stats.malformedLines += 1;
    }
  }
  return entries;
}

function percentile(sorted, fraction) {
  if (sorted.length === 0) return 0;
  return sorted[Math.min(sorted.length - 1, Math.ceil(fraction * sorted.length) - 1)];
}

function summary(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const sum = sorted.reduce((total, value) => total + value, 0);
  return { sum, mean: sorted.length ? sum / sorted.length : 0, p50: percentile(sorted, 0.5), p95: percentile(sorted, 0.95) };
}

export function scanLogs({ root, since, until, repoPattern = new RegExp(DEFAULT_REPO_PATTERN) }) {
  const stats = { files: 0, sessions: 0, malformedLines: 0, duplicateEntries: 0, mergedRequestLines: 0, firstTime: null, lastTime: null };
  const seenUuids = new Set();
  const requests = new Map();
  const tools = new Map();
  const sessions = new Map();
  const versions = new Map();
  const countedFiles = new Set();
  const { mains, subagents } = listFiles(root);

  function markCounted(file, session) {
    session.counted = true;
    if (countedFiles.has(file.path)) return;
    countedFiles.add(file.path);
    stats.files += 1;
  }

  function sessionFor(file) {
    if (!sessions.has(file.session)) sessions.set(file.session, { project: file.project, cwd: null, turns: [], orphan: { skills: [], requests: [] } });
    return sessions.get(file.session);
  }

  function accept(entry) {
    if (entry.type !== 'user' && entry.type !== 'assistant' && entry.type !== 'attachment') return false;
    const time = timeOf(entry);
    if (time === null || (until !== undefined && time > until)) return false;
    const counted = since === undefined || time >= since;
    if (typeof entry.uuid === 'string') {
      if (seenUuids.has(entry.uuid)) {
        if (counted) stats.duplicateEntries += 1;
        return { counted, duplicate: true };
      }
      seenUuids.add(entry.uuid);
    }
    if (counted) {
      stats.firstTime = stats.firstTime === null ? time : Math.min(stats.firstTime, time);
      stats.lastTime = stats.lastTime === null ? time : Math.max(stats.lastTime, time);
    }
    return { counted };
  }

  function addRequest(entry, turn, onToolUse) {
    const message = entry.message ?? {};
    if (message.model === '<synthetic>') return;
    const key = entry.requestId ?? message.id;
    if (typeof key !== 'string') return;
    let request = requests.get(key);
    if (request) stats.mergedRequestLines += 1;
    else {
      request = { model: safeName(message.model), time: timeOf(entry), usage: Object.fromEntries(TOKEN_FIELDS.map((field) => [field, 0])), tools: [] };
      requests.set(key, request);
      turn?.requests.push(request);
    }
    for (const field of TOKEN_FIELDS) request.usage[field] = Math.max(request.usage[field], Number(message.usage?.[field]) || 0);
    for (const block of contentBlocks(message)) {
      if (block.type !== 'tool_use' || typeof block.id !== 'string' || tools.has(block.id)) continue;
      const tool = { name: safeName(block.name), clis: [], bytes: 0, isError: false };
      tools.set(block.id, tool);
      request.tools.push(tool);
      onToolUse?.(block, tool, request);
    }
  }

  function activate(turn, skill, kind, time, request) {
    if (turn.skills.includes(skill)) return;
    turn.skills.push(skill);
    if (turn.activation === undefined) {
      turn.activation = time;
      turn.kind = kind;
      turn.activator = request;
    }
  }

  function activateFromTool(turn, block, tool, time, request) {
    if (block.name === 'Skill') {
      const skill = skillName(block.input?.skill ?? block.input?.command);
      if (skill) activate(turn, skill, 'skill', time, request);
    }
    if (block.name === 'Bash' && typeof block.input?.command === 'string') {
      tool.clis = cliCalls(block.input.command);
      for (const { skill } of tool.clis) activate(turn, skill, 'cli', time, request);
    }
  }

  function observeActivations(entry, turn) {
    const time = timeOf(entry);
    for (const block of contentBlocks(entry.message)) {
      if (block.type === 'tool_use') activateFromTool(turn, block, {}, time, undefined);
    }
  }

  function addResults(entry) {
    if (entry.type !== 'user') return;
    for (const block of contentBlocks(entry.message)) {
      if (block.type !== 'tool_result') continue;
      const tool = tools.get(block.tool_use_id);
      if (!tool) continue;
      tool.bytes += resultBytes(block);
      tool.isError ||= block.is_error === true;
    }
  }

  const promptTurns = new Map();
  for (const file of mains) {
    const session = sessionFor(file);
    let turn = null;
    for (const entry of readEntries(file.path, stats)) {
      const accepted = accept(entry);
      if (!accepted) continue;
      if (accepted.counted) markCounted(file, session);
      if (accepted.duplicate) {
        if (promptText(entry) !== null) turn = promptTurns.get(entry.uuid) ?? null;
        continue;
      }
      session.cwd ??= typeof entry.cwd === 'string' ? entry.cwd : null;
      if (typeof entry.version === 'string' && SAFE_VERSION.test(entry.version)) session.version ??= entry.version;
      const text = promptText(entry);
      if (text !== null && turn && INTERRUPTED.test(text.trimStart())) turn.interrupted = true;
      if (text !== null) {
        turn = { start: timeOf(entry), skills: [], requests: [], counted: accepted.counted };
        session.turns.push(turn);
        if (typeof entry.uuid === 'string') promptTurns.set(entry.uuid, turn);
        const skill = slashSkill(text);
        if (skill) activate(turn, skill, 'slash', turn.start);
        continue;
      }
      if (entry.type === 'assistant') {
        const target = turn ?? session.orphan;
        if (accepted.counted) addRequest(entry, target, (block, tool, request) => activateFromTool(target, block, tool, timeOf(entry), request));
        else observeActivations(entry, target);
      }
      if (accepted.counted) addResults(entry);
    }
  }

  for (const file of subagents) {
    const session = sessionFor(file);
    for (const entry of readEntries(file.path, stats)) {
      const accepted = accept(entry);
      if (!accepted) continue;
      if (accepted.counted) markCounted(file, session);
      if (accepted.duplicate) continue;
      if (entry.type === 'assistant') {
        const time = timeOf(entry);
        const index = session.turns.findLastIndex((candidate) => candidate.start <= time);
        const turn = index === -1 ? session.orphan : session.turns[index];
        if (accepted.counted) addRequest(entry, turn, (block, tool, request) => activateFromTool(turn, block, tool, time, request));
        else observeActivations(entry, turn);
      }
      if (accepted.counted) addResults(entry);
    }
  }

  const rows = new Map();
  const rowFor = (skill, bucket) => {
    const key = `${skill}\u0000${bucket}`;
    if (!rows.has(key)) rows.set(key, { skill, bucket, kinds: {}, segments: [], segmentTools: [], outcomes: [], turnRequests: [], preActivation: { requests: 0, ...Object.fromEntries(TOKEN_FIELDS.map((field) => [field, 0])) } });
    return rows.get(key);
  };

  for (const session of sessions.values()) {
    if (session.counted) {
      stats.sessions += 1;
      if (session.version) versions.set(session.version, (versions.get(session.version) ?? 0) + 1);
    }
    const bucket = session.project.includes(AGENT_PROJECT_MARK) ? 'agent' : session.cwd !== null && repoPattern.test(session.cwd) ? 'dev' : 'use';
    for (const turn of [...session.turns, session.orphan]) {
      if (turn.requests.length === 0 && !(turn.counted && turn.skills.length > 0)) continue;
      const skill = turn.skills.length === 0 ? UNATTRIBUTED : turn.skills.length === 1 ? turn.skills[0] : SHARED;
      const row = rowFor(skill, bucket);
      const kind = turn.kind ?? 'none';
      row.kinds[kind] = (row.kinds[kind] ?? 0) + 1;
      const inSegment = skill === UNATTRIBUTED ? turn.requests : turn.requests.filter((request) => request.time > turn.activation);
      for (const request of turn.requests) {
        if (inSegment.includes(request)) continue;
        row.preActivation.requests += 1;
        for (const field of TOKEN_FIELDS) row.preActivation[field] += request.usage[field];
      }
      const activator = skill !== UNATTRIBUTED && turn.activator && !inSegment.includes(turn.activator) ? [turn.activator] : [];
      row.segments.push(inSegment);
      row.segmentTools.push([...activator, ...inSegment]);
      const times = inSegment.map((request) => request.time).filter((time) => time !== null);
      const begin = skill !== UNATTRIBUTED && turn.activation !== undefined && turn.activation !== null ? turn.activation : Math.min(...times);
      row.outcomes.push({
        interrupted: turn.interrupted === true,
        toolError: [...activator, ...inSegment].some((request) => request.tools.some((tool) => tool.isError)),
        seconds: times.length ? Math.max(0, Math.round((Math.max(...times) - begin) / 1000)) : 0,
      });
      row.turnRequests.push(...turn.requests);
    }
  }

  const report = {
    period: { from: stats.firstTime === null ? null : new Date(stats.firstTime).toISOString(), to: stats.lastTime === null ? null : new Date(stats.lastTime).toISOString() },
    files: stats.files,
    sessions: stats.sessions,
    malformedLines: stats.malformedLines,
    duplicateEntries: stats.duplicateEntries,
    mergedRequestLines: stats.mergedRequestLines,
    claudeCodeVersions: Object.fromEntries([...versions].sort()),
    rows: [],
  };
  for (const row of [...rows.values()].sort((a, b) => a.skill.localeCompare(b.skill) || a.bucket.localeCompare(b.bucket))) {
    const models = {};
    const toolCalls = {};
    const cli = {};
    for (const request of row.segments.flat()) models[request.model] = (models[request.model] ?? 0) + 1;
    for (const request of row.segmentTools.flat()) {
      for (const tool of request.tools) toolCalls[tool.name] = (toolCalls[tool.name] ?? 0) + 1;
    }
    for (const request of row.turnRequests) {
      for (const tool of request.tools) {
        const isShared = tool.clis.length > 1;
        for (const call of tool.clis) {
          const key = `${call.skill} ${call.subcommand}`;
          cli[key] ??= { calls: 0, errors: 0, bytes: [] };
          cli[key].calls += 1;
          if (isShared) continue;
          cli[key].errors += tool.isError ? 1 : 0;
          cli[key].bytes.push(tool.bytes);
        }
        if (!isShared) continue;
        cli[MULTI_CALL] ??= { calls: 0, errors: 0, bytes: [] };
        cli[MULTI_CALL].calls += 1;
        cli[MULTI_CALL].errors += tool.isError ? 1 : 0;
        cli[MULTI_CALL].bytes.push(tool.bytes);
      }
    }
    const tokens = Object.fromEntries(TOKEN_FIELDS.map((field) => [field, summary(row.segments.map((segment) => segment.reduce((total, request) => total + request.usage[field], 0)))]));
    const toolBytes = row.segmentTools.map((segment) => segment.reduce((total, request) => total + request.tools.reduce((sum, tool) => sum + tool.bytes, 0), 0));
    report.rows.push({
      skill: row.skill,
      bucket: row.bucket,
      segments: { total: row.segments.length, byActivation: row.kinds },
      models,
      requests: summary(row.segments.map((segment) => segment.length)),
      tokens,
      toolCalls,
      toolResultBytes: summary(toolBytes),
      cli: Object.fromEntries(Object.entries(cli).sort().map(([key, value]) => {
        const bytes = summary(value.bytes);
        return [key, { calls: value.calls, errors: value.errors, outputBytes: { p50: bytes.p50, p95: bytes.p95 } }];
      })),
      preActivation: row.preActivation,
      outcomes: { interrupted: row.outcomes.filter((one) => one.interrupted).length, withToolError: row.outcomes.filter((one) => one.toolError).length, seconds: summary(row.outcomes.map((one) => one.seconds)) },
    });
  }
  return report;
}

function fixed(value) {
  return Number.isInteger(value) ? String(value) : value.toFixed(1);
}

function table(header, lines) {
  return [`| ${header.join(' | ')} |`, `|${header.map(() => '---').join('|')}|`, ...lines.map((line) => `| ${line.join(' | ')} |`)].join('\n');
}

function entriesText(object) {
  return Object.entries(object).map(([key, value]) => `${key} ${value}`).join(', ');
}

export function formatMarkdown(report) {
  const out = [
    '# Token audit: session logs',
    '',
    `- period: ${report.period.from ?? '-'} .. ${report.period.to ?? '-'}`,
    `- files ${report.files}, sessions ${report.sessions}, malformed lines ${report.malformedLines}, duplicate entries ${report.duplicateEntries}, merged request lines ${report.mergedRequestLines}`,
    `- Claude Code versions: ${entriesText(report.claudeCodeVersions) || '-'}`,
    '',
    '## Segments and token sums',
    '',
    table(
      ['skill', 'bucket', 'segments', 'activation', 'requests', ...TOKEN_FIELDS, 'tool result bytes', 'pre-activation requests', 'pre-activation input+cache'],
      report.rows.map((row) => [row.skill, row.bucket, row.segments.total, entriesText(row.segments.byActivation), row.requests.sum, ...TOKEN_FIELDS.map((field) => row.tokens[field].sum), row.toolResultBytes.sum, row.preActivation.requests, row.preActivation.input_tokens + row.preActivation.cache_creation_input_tokens + row.preActivation.cache_read_input_tokens]),
    ),
    '',
    '## Per-segment statistics (mean / p50 / p95)',
    '',
    table(
      ['skill', 'bucket', 'requests', ...TOKEN_FIELDS, 'tool result bytes'],
      report.rows.map((row) => [row.skill, row.bucket, ...[row.requests, ...TOKEN_FIELDS.map((field) => row.tokens[field]), row.toolResultBytes].map((value) => `${fixed(value.mean)} / ${value.p50} / ${value.p95}`)]),
    ),
    '',
    '## Models and tool calls',
    '',
    table(['skill', 'bucket', 'models', 'tool calls'], report.rows.map((row) => [row.skill, row.bucket, entriesText(row.models) || '-', entriesText(row.toolCalls) || '-'])),
    '',
    '## CLI subcommands',
    '',
    table(
      ['skill', 'bucket', 'subcommand', 'calls', 'errors', 'output bytes p50', 'output bytes p95'],
      report.rows.flatMap((row) => Object.entries(row.cli).map(([key, value]) => [row.skill, row.bucket, key, value.calls, value.errors, value.outputBytes.p50, value.outputBytes.p95])),
    ),
    '',
    '## Segment outcomes and duration',
    '',
    table(
      ['skill', 'bucket', 'segments', 'interrupted by the user', 'with a tool error', 'seconds mean / p50 / p95'],
      report.rows.map((row) => [row.skill, row.bucket, row.segments.total, row.outcomes.interrupted, row.outcomes.withToolError, `${fixed(row.outcomes.seconds.mean)} / ${row.outcomes.seconds.p50} / ${row.outcomes.seconds.p95}`]),
    ),
    '',
  ];
  return out.join('\n');
}

function parseOptions(argv) {
  const options = { root: join(homedir(), '.claude', 'projects'), json: false };
  for (let index = 0; index < argv.length; index += 1) {
    const arg = argv[index];
    if (arg === '--json') {
      options.json = true;
      continue;
    }
    const value = argv[index + 1];
    if (value === undefined) return null;
    index += 1;
    if (arg === '--root') options.root = value;
    else if (arg === '--since' || arg === '--until') {
      const time = Date.parse(value);
      if (Number.isNaN(time)) return null;
      options[arg.slice(2)] = time;
    } else if (arg === '--repo-pattern') {
      try {
        options.repoPattern = new RegExp(value);
      } catch {
        return null;
      }
    } else return null;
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
    report = scanLogs(options);
  } catch (error) {
    const code = typeof error?.code === 'string' && /^E[A-Z0-9]+$/.test(error.code) ? error.code : 'unknown';
    process.stderr.write(`scan-logs: scan failed (${code})\n`);
    process.exit(1);
  }
  process.stdout.write(options.json ? `${JSON.stringify(report, null, 2)}\n` : formatMarkdown(report));
}
