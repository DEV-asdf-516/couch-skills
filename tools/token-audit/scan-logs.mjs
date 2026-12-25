#!/usr/bin/env node
import { homedir } from 'node:os';
import { join } from 'node:path';
import { pathToFileURL } from 'node:url';
import { cliCalls } from './cli-calls.mjs';
import { formatMarkdown } from './log-report.mjs';
import { AGENT_PROJECT_MARK, INTERRUPTED, SAFE_VERSION, contentBlocks, listFiles, promptText, readEntries, resultBytes, safeName, skillName, slashSkill, timeOf } from './log-entries.mjs';
import { MULTI_CALL, SHARED, TOKEN_FIELDS, UNATTRIBUTED, summary } from './metrics.mjs';

export { cliCalls } from './cli-calls.mjs';
export { formatMarkdown } from './log-report.mjs';

const DEFAULT_REPO_PATTERN = String.raw`[\\/]couch-skills(?:[-.][^\\/]*)?(?:[\\/]|$)`;
const USAGE = 'usage: node tools/token-audit/scan-logs.mjs [--root <dir>] [--since <iso>] [--until <iso>] [--repo-pattern <regex>] [--json]';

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
