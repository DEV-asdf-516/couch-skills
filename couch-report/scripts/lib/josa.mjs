const HANGUL_START = 0xac00;
const HANGUL_END = 0xd7a3;
const RIEUL = 8;
const TRAILING = /[\s)\]}"'”’」』>》〉]+$/u;
const DIGIT_SOUND = ['other', 'rieul', 'none', 'other', 'none', 'none', 'other', 'rieul', 'rieul', 'none'];
const LETTER_SOUND = { L: 'rieul', R: 'rieul', M: 'other', N: 'other' };
const POWER_SOUND = ['other', 'other', 'other'];
const MYRIAD_SOUND = { 1: 'other', 2: 'other', 3: 'none' };
const UNIT_SOUND = {
  '%': 'none',
  '%p': 'none',
  pp: 'none',
  ms: 'none',
  ns: 'none',
  us: 'none',
  µs: 'none',
  s: 'none',
  min: 'other',
  h: 'other',
  x: 'none',
  px: 'rieul',
  pt: 'none',
  B: 'none',
  KB: 'none',
  MB: 'none',
  GB: 'none',
  TB: 'none',
  PB: 'none',
  bps: 'none',
  Kbps: 'none',
  Mbps: 'none',
  Gbps: 'none',
  rps: 'none',
  qps: 'none',
  tps: 'none',
};
const PAIRS = { 은: '는', 이: '가', 을: '를', 과: '와' };
const SECOND = Object.fromEntries(Object.entries(PAIRS).map(([batchim, plain]) => [plain, batchim]));
const NOTATION = /^(?:(은|는|이|가|을|를|과|와)\((은|는|이|가|을|를|과|와)\)|\(으\)로)/u;
const BARE = /^(으로|로|은|는|이|가|을|를|과|와)/u;
const BOUNDARY = /^(?:$|[\s.,!?;:)\]」』”’"'·…])/u;
const COMPOUND = /^(?:부터|서|써|는|도|의|만)(?:$|[\s.,!?;:)\]」』”’"'·…])/u;

function numberSound(digits) {
  const integer = digits.replaceAll(',', '');
  if (/^0+$/.test(integer)) return 'other';
  const zeros = integer.length - integer.replace(/0+$/, '').length;
  if (zeros === 0) return DIGIT_SOUND[Number(integer.at(-1))];
  if (zeros % 4 !== 0) return POWER_SOUND[(zeros % 4) - 1];
  return MYRIAD_SOUND[zeros / 4] ?? null;
}

function wordSound(word) {
  const last = word.at(-1);
  if (/^[a-z]{2,}ing$/i.test(word)) return 'other';
  if (/[A-Z]/.test(last)) return LETTER_SOUND[last] ?? 'none';
  const lower = word.toLowerCase();
  if (lower.endsWith('ng')) return 'other';
  if (last === 'l') return 'rieul';
  if ('kmnp'.includes(last)) return 'other';
  return 'none';
}

export function finalSound(text) {
  const trimmed = text.replace(TRAILING, '');
  const last = trimmed.at(-1);
  if (last === undefined) return null;
  const code = last.codePointAt(0);
  if (code >= HANGUL_START && code <= HANGUL_END) {
    const jong = (code - HANGUL_START) % 28;
    if (jong === 0) return 'none';
    return jong === RIEUL ? 'rieul' : 'other';
  }
  const unit = /\d\s*(%p|%|[A-Za-zµ]+)$/u.exec(trimmed);
  if (unit && Object.hasOwn(UNIT_SOUND, unit[1])) return UNIT_SOUND[unit[1]];
  const decimal = /\d\.(\d+)$/.exec(trimmed);
  if (decimal) return DIGIT_SOUND[Number(decimal[1].at(-1))];
  const number = /\d[\d,]*$/.exec(trimmed);
  if (number) return numberSound(number[0]);
  const word = /[A-Za-z]+$/.exec(trimmed);
  if (word) return wordSound(word[0]);
  return null;
}

function choose(particle, sound) {
  if (particle === '으로' || particle === '로') return sound === 'other' ? '으로' : '로';
  const batchim = Object.hasOwn(PAIRS, particle) ? particle : SECOND[particle];
  return sound === 'none' ? PAIRS[batchim] : batchim;
}

export function attachParticle(previous, text) {
  const notation = NOTATION.exec(text);
  if (notation) {
    const [written, first, second] = notation;
    const paired = first === undefined || PAIRS[first] === second || SECOND[first] === second;
    const sound = finalSound(previous);
    if (!paired || sound === null) return text;
    return choose(first ?? '로', sound) + text.slice(written.length);
  }
  const bare = BARE.exec(text);
  if (!bare) return text;
  const rest = text.slice(bare[0].length);
  const joins = BOUNDARY.test(rest) || (['으로', '로', '과', '와'].includes(bare[1]) && COMPOUND.test(rest));
  const sound = finalSound(previous);
  if (!joins || sound === null) return text;
  return choose(bare[1], sound) + rest;
}
