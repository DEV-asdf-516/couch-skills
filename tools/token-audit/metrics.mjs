export const SKILLS = ['couch-review', 'couch-report', 'couch-prose', 'couch-handover', 'couch-toss'];
export const SHARED = 'shared';
export const UNATTRIBUTED = 'unattributed';
export const MULTI_CALL = 'multi-call';
export const TOKEN_FIELDS = ['input_tokens', 'output_tokens', 'cache_creation_input_tokens', 'cache_read_input_tokens'];

function percentile(sorted, fraction) {
  if (sorted.length === 0) return 0;
  return sorted[Math.min(sorted.length - 1, Math.ceil(fraction * sorted.length) - 1)];
}

export function summary(values) {
  const sorted = [...values].sort((a, b) => a - b);
  const sum = sorted.reduce((total, value) => total + value, 0);
  return { sum, mean: sorted.length ? sum / sorted.length : 0, p50: percentile(sorted, 0.5), p95: percentile(sorted, 0.95) };
}
