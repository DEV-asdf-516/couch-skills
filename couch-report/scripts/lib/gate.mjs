import { existsSync, readFileSync, realpathSync, writeSync } from 'node:fs';
import { join, resolve } from 'node:path';
import { fileURLToPath } from 'node:url';
import { performance } from 'node:perf_hooks';
import { sha256, verifyExport } from './integrity.mjs';
import { readRegistry, updateRegistry, workspaceOf } from './workspace.mjs';

const CLI = fileURLToPath(new URL('../cli.mjs', import.meta.url));
const GENERATOR = /<meta name="generator" content="couch-report /;
const MAX_RESPONSE = 4096;
const MAX_LINES = 5;
const EDIT_TOOLS = new Set(['Write', 'Edit', 'MultiEdit']);
const PUBLISH_TOOLS = new Set(['mcp__claude-artifacts__publish_files', 'mcp__claude-artifacts__publish_version']);

const real = (path) => (existsSync(path) ? realpathSync(path) : resolve(path));
const quote = (path) => "'" + path.replaceAll("'", "'\\''") + "'";
const exportCommand = (dir) => 'node ' + quote(CLI) + ' export ' + quote(join(dir, 'report.json'));

function targets(input) {
  const tool = input.tool_input ?? {};
  const files = Array.isArray(tool.files) ? tool.files : [];
  const paths =
    input.tool_name === 'SendUserFile'
      ? files.map((f) => real(resolve(input.cwd ?? '.', typeof f === 'string' ? f : f.path)))
      : files.filter((f) => typeof f?.path === 'string').map((f) => real(resolve(input.cwd ?? '.', f.path)));
  const contents = [tool.content, ...files.map((f) => f?.content)].filter((c) => typeof c === 'string');
  return { paths, contents };
}

async function validExports(dirs) {
  const results = new Map();
  for (const dir of dirs) {
    try {
      results.set(dir, await verifyExport(dir));
    } catch (error) {
      results.set(dir, { valid: false, reasons: [error.message], outputs: [] });
    }
  }
  return results;
}

export async function decidePreToolUse(input) {
  const registry = readRegistry();
  const slug = input.tool_input?.slug;
  if (input.tool_name === 'mcp__claude-artifacts__edit_version' && slug !== undefined && Object.hasOwn(registry.slugs, slug)) {
    return { decision: 'deny', reason: `artifact ${slug} holds an exported couch-report; edit report.json, run export and publish the exported file with publish_files` };
  }
  const { paths, contents } = targets(input);
  const inside = paths.map((path) => ({ path, dir: workspaceOf(registry, path) })).filter((p) => p.dir);
  const marked = contents.filter((c) => GENERATOR.test(c));
  if (!inside.length && !marked.length) return { decision: 'allow', reason: '' };
  const dirs = marked.length ? Object.keys(registry.workspaces) : [...new Set(inside.map((p) => p.dir))];
  const verified = await validExports(dirs);
  const problems = [];
  for (const { path, dir } of inside) {
    const result = verified.get(dir);
    if (!result.valid) problems.push(...result.reasons.map((r) => `${path}: ${r}`));
    else if (!result.outputs.some(file => real(file) === path)) problems.push(`${path}: not an exported file in out/`);
  }
  const exportedHashes = new Set(
    [...verified.values()].filter((r) => r.valid).flatMap((r) => r.outputs.map((file) => sha256(readFileSync(file)))),
  );
  for (const content of marked) {
    if (!exportedHashes.has(sha256(content))) problems.push('inline content carries the couch-report generator meta but is not a valid exported file');
  }
  if (!problems.length) return { decision: 'allow', reason: '' };
  const commands = [...new Set(inside.map((p) => p.dir))].map(exportCommand);
  const tool = input.tool_name === 'SendUserFile' ? 'SendUserFile' : 'publish_files';
  return {
    decision: 'deny',
    reason: [...problems.slice(0, MAX_LINES), `fix the report, then run ${commands.join(' && ') || 'export'} and deliver the output path with ${tool}`].join('\n'),
  };
}

function slugOf(response) {
  return /\\?"slug\\?"\s*:\s*\\?"([\w.-]+)/.exec(JSON.stringify(response ?? ''))?.[1];
}

export async function onPostToolUse(input) {
  if (EDIT_TOOLS.has(input.tool_name)) {
    const dir = workspaceOf(readRegistry(), real(resolve(input.cwd ?? '.', input.tool_input.file_path)));
    if (dir) {
      updateRegistry((registry) => {
        const entry = registry.workspaces[dir];
        if (input.session_id !== undefined && !entry.sessions.includes(input.session_id)) entry.sessions.push(input.session_id);
        entry.stale = true;
      });
    }
    return null;
  }
  if (PUBLISH_TOOLS.has(input.tool_name)) {
    const slug = slugOf(input.tool_response);
    const { decision } = await decidePreToolUse(input);
    const { paths, contents } = targets(input);
    const registry = readRegistry();
    const dir = paths.map((p) => workspaceOf(registry, p)).find(Boolean);
    const ours = Boolean(dir) || contents.some((c) => GENERATOR.test(c));
    if (slug && ours && decision === 'allow') {
      updateRegistry((r) => {
        r.slugs[slug] = dir ?? '';
      });
    }
  }
  return null;
}

export async function onStop(input) {
  if (input.stop_hook_active) return null;
  const registry = readRegistry();
  const mine = Object.entries(registry.workspaces).filter(([, entry]) => entry.sessions.includes(input.session_id));
  const pending = [];
  for (const [dir] of mine) {
    const inputFile = join(dir, 'report.json');
    if (!existsSync(inputFile)) continue;
    const result = await verifyExport(dir);
    if (!result.valid) pending.push({ dir, reason: result.reasons[0], report: sha256(readFileSync(inputFile)) });
  }
  if (!pending.length) return null;
  const fingerprint = sha256(JSON.stringify(pending));
  if ((registry.stops[fingerprint] ?? 0) >= 2) return null;
  updateRegistry((r) => {
    r.stops[fingerprint] = (r.stops[fingerprint] ?? 0) + 1;
  });
  const lines = pending.slice(0, MAX_LINES).map((p) => `${p.dir}: ${p.reason}. Run ${exportCommand(p.dir)}`);
  return { decision: 'block', reason: ['couch-report has unexported or invalid reports:', ...lines].join('\n') };
}

const reasonOf = (response) =>
  response.hookSpecificOutput
    ? { value: response.hookSpecificOutput.permissionDecisionReason, set: (v) => (response.hookSpecificOutput.permissionDecisionReason = v) }
    : { value: response.reason, set: (v) => (response.reason = v) };

function serialize(response) {
  let text = JSON.stringify(response);
  while (Buffer.byteLength(text) > MAX_RESPONSE) {
    const { value, set } = reasonOf(response);
    const keep = Buffer.byteLength(value) - (Buffer.byteLength(text) - MAX_RESPONSE) - 8;
    set(Buffer.from(value).subarray(0, Math.max(0, keep)).toString().replace(/\uFFFD+$/, ''));
    text = JSON.stringify(response);
  }
  return text;
}

export function runHook({ deadlineMs, block, handle }) {
  let done = false;
  const respond = (response) => {
    if (done) return;
    done = true;
    if (response) {
      const text = serialize(response);
      try {
        writeSync(1, text);
      } catch (error) {
        try {
          writeSync(2, `couch-report hook: response not delivered (${error.code ?? error.message}): ${reasonOf(response).value}\n`);
        } finally {
          process.exit(2);
        }
      }
    }
    process.exit(0);
  };
  setTimeout(() => respond(block('couch-report hook deadline reached before the check finished')), Math.max(0, deadlineMs - performance.now()));
  (async () => {
    let raw = '';
    for await (const chunk of process.stdin) raw += chunk;
    const fault = process.env.COUCH_REPORT_FAULT;
    if (fault === 'throw') throw new Error('injected fault');
    if (fault === 'hang') await new Promise(() => {});
    return handle(JSON.parse(raw));
  })().then(respond, (error) => respond(block(`couch-report hook error: ${error.message}`)));
}
