import { readFileSync } from 'node:fs';

export const escapeKey = (key) => key.replaceAll('~', '~0').replaceAll('/', '~1');

function parseJson(src) {
  const positions = new Map();
  let i = 0;
  const fail = (message, at = i) => {
    throw Object.assign(new Error(message), { offset: at });
  };
  const ws = () => {
    while (i < src.length && ' \t\n\r'.includes(src[i])) i++;
  };
  const string = () => {
    const start = i++;
    while (i < src.length && src[i] !== '"') i += src[i] === '\\' ? 2 : 1;
    if (i >= src.length) fail('unterminated string', start);
    i++;
    try {
      return JSON.parse(src.slice(start, i));
    } catch {
      return fail('invalid string', start);
    }
  };
  const value = (pointer, at) => {
    ws();
    positions.set(pointer, at ?? i);
    const ch = src[i];
    if (ch === '{') {
      i++;
      const obj = {};
      ws();
      if (src[i] === '}') {
        i++;
        return obj;
      }
      for (;;) {
        ws();
        if (src[i] !== '"') fail('expected property name');
        const keyAt = i;
        const key = string();
        if (Object.hasOwn(obj, key)) fail(`duplicate key "${key}"`, keyAt);
        ws();
        if (src[i] !== ':') fail("expected ':'");
        i++;
        const member = value(`${pointer}/${escapeKey(key)}`, keyAt);
        Object.defineProperty(obj, key, { value: member, enumerable: true, writable: true, configurable: true });
        ws();
        if (src[i] === ',') {
          i++;
          continue;
        }
        if (src[i] === '}') {
          i++;
          return obj;
        }
        fail("expected ',' or '}'");
      }
    }
    if (ch === '[') {
      i++;
      const arr = [];
      ws();
      if (src[i] === ']') {
        i++;
        return arr;
      }
      for (;;) {
        arr.push(value(`${pointer}/${arr.length}`));
        ws();
        if (src[i] === ',') {
          i++;
          continue;
        }
        if (src[i] === ']') {
          i++;
          return arr;
        }
        fail("expected ',' or ']'");
      }
    }
    if (ch === '"') return string();
    for (const [word, literal] of [['true', true], ['false', false], ['null', null]]) {
      if (src.startsWith(word, i)) {
        i += word.length;
        return literal;
      }
    }
    const number = /-?(0|[1-9][0-9]*)(\.[0-9]+)?([eE][+-]?[0-9]+)?/y;
    number.lastIndex = i;
    const match = number.exec(src);
    if (!match) fail(i >= src.length ? 'unexpected end of input' : `unexpected character '${ch}'`);
    i = number.lastIndex;
    return Number(match[0]);
  };

  const lineStarts = [0];
  for (let k = 0; k < src.length; k++) if (src[k] === '\n') lineStarts.push(k + 1);
  const position = (offset) => {
    let lo = 0;
    let hi = lineStarts.length - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (lineStarts[mid] <= offset) lo = mid;
      else hi = mid - 1;
    }
    return { line: lo + 1, column: offset - lineStarts[lo] + 1 };
  };

  try {
    const result = value('');
    ws();
    if (i < src.length) fail('unexpected content after JSON value');
    const locate = (pointer) => {
      let p = pointer;
      while (!positions.has(p)) p = p.slice(0, p.lastIndexOf('/'));
      return position(positions.get(p));
    };
    return { report: result, locate };
  } catch (error) {
    if (error.offset === undefined) throw error;
    throw Object.assign(new Error(`invalid JSON: ${error.message}`), position(error.offset));
  }
}

export function loadReport(path) {
  const src = readFileSync(path, 'utf8');
  return parseJson(src.charCodeAt(0) === 0xfeff ? src.slice(1) : src);
}
