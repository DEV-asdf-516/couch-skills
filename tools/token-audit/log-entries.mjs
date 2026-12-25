import { readdirSync, readFileSync } from 'node:fs';
import { basename, join, sep } from 'node:path';
import { SKILLS } from './metrics.mjs';

export const AGENT_PROJECT_MARK = 'couch-toss-workflows';
const LOCAL_COMMAND_TAGS = ['<local-command-caveat>', '<local-command-stdout>', '<local-command-stderr>'];
const SAFE_NAME = /^[A-Za-z0-9_.:<>[\]-]{1,100}$/;
export const SAFE_VERSION = /^\d+\.\d+\.\d+$/;
export const INTERRUPTED = /^\[Request interrupted by user/;

export function skillName(value) {
  if (typeof value !== 'string') return null;
  const name = value.replace(/^\//, '').split(':').pop();
  return SKILLS.includes(name) ? name : null;
}

export function safeName(value) {
  return typeof value === 'string' && SAFE_NAME.test(value) ? value : 'other';
}

export function contentBlocks(message) {
  const content = message?.content;
  if (typeof content === 'string') return [{ type: 'text', text: content }];
  return Array.isArray(content) ? content : [];
}

export function promptText(entry) {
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

export function slashSkill(text) {
  const match = /<command-name>([^<]*)<\/command-name>/.exec(text);
  return match ? skillName(match[1].trim()) : null;
}

export function resultBytes(block) {
  const content = block.content;
  if (typeof content === 'string') return Buffer.byteLength(content);
  if (!Array.isArray(content)) return 0;
  let bytes = 0;
  for (const inner of content) bytes += Buffer.byteLength(inner.type === 'text' ? String(inner.text ?? '') : JSON.stringify(inner));
  return bytes;
}

export function timeOf(entry) {
  const time = Date.parse(entry.timestamp);
  return Number.isNaN(time) ? null : time;
}

export function listFiles(root) {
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

export function readEntries(path, stats) {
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
