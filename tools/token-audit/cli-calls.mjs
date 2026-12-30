const REPORT_COMMANDS = ['init', 'audit', 'freeze', 'lint', 'fix', 'build', 'check', 'export', 'install', 'uninstall', 'doctor', 'explain'];
const REVIEW_COMMANDS = ['pages', 'plan', 'remap', 'build', 'ack', 'registered', 'published', 'link'];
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
