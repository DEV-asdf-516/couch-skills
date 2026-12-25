const MASKS = [/^(`{3,}|~{3,})[^\n]*\n[\s\S]*?(?:^\1[^\n]*$|$(?![\s\S]))/gmu, /`[^`\n]+`/gu, /^>.*$/gmu, /https?:\/\/[^\s)]+/gu, /"[^"\n]+"|“[^”\n]+”/gu];
const POLITE_END = /(?:입니다|합니다|이에요|예요|해요)(?=[.]?$)/u;
const MIN_REPEAT = 10;

function sentences(text) {
  const masked = MASKS.reduce((out, mask) => out.replace(mask, (found) => found.replace(/[^\n]/g, '￼')), text.normalize('NFC').replace(/\r\n?/g, '\n'));
  return masked.split('\n').flatMap((line, index) => {
    const body = line.replace(/^\s*(?:#{1,6}|[-*+]|\d+[.)])\s+/u, '');
    return body
      .split(/(?<=[.!?])\s+/u)
      .map((sentence) => ({ line: index + 1, text: sentence.trim() }))
      .filter((sentence) => sentence.text);
  });
}

export function check(text, rules) {
  const found = [];
  const seen = new Map();
  for (const sentence of sentences(text)) {
    const forms = [sentence.text, sentence.text.replace(POLITE_END, '')];
    for (const rule of rules) {
      const match = rule.patterns.flatMap(({ re }) => forms.map((form) => new RegExp(re, 'u').exec(form))).find(Boolean);
      if (match) found.push({ line: sentence.line, id: rule.id, message: `"${match[0].trim()}"`, purpose: rule.purpose });
    }
    if (sentence.text.length < MIN_REPEAT || !/[\p{L}\p{N}]/u.test(sentence.text)) continue;
    if (seen.has(sentence.text)) found.push({ line: sentence.line, id: 'PROSE-008', message: `${seen.get(sentence.text)}번째 줄과 같은 문장` });
    else seen.set(sentence.text, sentence.line);
  }
  return found;
}
