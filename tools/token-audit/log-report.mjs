import { TOKEN_FIELDS } from './metrics.mjs';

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
