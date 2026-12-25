import { appendFileSync, existsSync, readFileSync, writeFileSync } from 'node:fs';
import { join } from 'node:path';
const [log, control] = process.argv.slice(2, 4);
const args = process.argv.slice(4);
appendFileSync(log, JSON.stringify({ args: args.length, bytes: args.reduce((sum, arg) => sum + Buffer.byteLength(arg), 0) }) + '\n');
const input = JSON.parse(args[args.indexOf('-p') + 1]);
const text = readFileSync(join(process.cwd(), input.request_id + '-request.txt'), 'utf8');
const plan = existsSync(control) ? JSON.parse(readFileSync(control, 'utf8')) : {};
const doc = text.slice(text.lastIndexOf('\nv: 1\n') + 1);
const field = (name) => new RegExp('^' + name + ': (.*)$', 'm').exec(doc)[1];
const identity = ['run_id', 'round', 'request_id', 'snapshot_id'].map((name) => name + ': ' + field(name)).join('\n');
const rows = (name, header, list) => (list.length ? name + '[' + list.length + ']{' + header + '}:\n' + list.map((row) => '  ' + row).join('\n') : name + ': []');
const step = (plan.rounds ?? [])[Number(field('round')) - 1] ?? {};
let reply = 'v: 1\ntype: SESSION_READY\n' + identity + '\n';
if (field('type') !== 'SESSION_INIT') {
  const table = /^artifacts\[\d+\]\{[^}]*\}:\n((?:  .*\n?)*)/m.exec(doc);
  const artifacts = table ? table[1].trimEnd().split('\n').map((row) => row.trim().split(',')[0]) : [];
  const findings = step.findings ?? [];
  reply = ['v: 1', 'type: REVIEW_RESPONSE', identity, 'verdict: ' + (findings.length ? 'CHANGES_REQUESTED' : 'APPROVE'),
    rows('findings', 'id,severity,path,line,issue,fix', findings.map((id) => id + ',P2,code.txt,1,' + plan.issue + ' ' + id + ',' + plan.fix + ' ' + id)),
    rows('resolved', 'id,status', (step.resolved ?? []).map((id) => id + ',RESOLVED')), 'requests: []',
    rows('verification', 'artifact_id,status,method', artifacts.map((id) => id + ',INSPECTED,PATCH_REVIEW'))].join('\n') + '\n';
}
writeFileSync(join(process.env.COUCH_TOSS_REPLIES, input.request_id + '-reply.txt'), reply);
const label = input.composer_label;
const result = { status: 'DONE', failed_step: null, sent: input.start_at === 'wait_reply' ? 0 : 1, project_name: input.project_name,
  account_label: input.account_label ?? 'Bench Pro', chat_url: input.chat_url ?? 'https://chatgpt.com/g/g-p-0123456789abcdef-reviews/c/bench-1',
  model_label: input.model_label, label_before_send: label, label_after_send: label, label_after_reply: label, visible_options: [] };
const events = [{ type: 'system', subtype: 'init', mcp_servers: [{ name: 'claude-in-chrome', status: 'connected' }] },
  { type: 'assistant', message: { content: [{ type: 'tool_use', id: 't1', name: 'mcp__claude-in-chrome__navigate', input: {} }] } },
  { type: 'user', message: { content: [{ type: 'tool_result', tool_use_id: 't1', content: [{ type: 'text', text: 'page' }] }] } }];
if (!step.fail) events.push({ type: 'assistant', message: { content: [{ type: 'tool_use', id: 't2', name: 'StructuredOutput', input: result }] } });
events.push({ type: 'result', result: 'done' });
process.stdout.write(events.map((event) => JSON.stringify(event)).join('\n') + '\n');
