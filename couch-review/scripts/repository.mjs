import { execFileSync } from 'node:child_process';
import { createHash } from 'node:crypto';
import { lstatSync, readFileSync, readlinkSync, realpathSync } from 'node:fs';
import { dirname, isAbsolute, join, relative, resolve, sep } from 'node:path';

export function readJson(file, fallback) {
  try {
    return JSON.parse(readFileSync(file, 'utf8'));
  } catch (error) {
    if (error.code === 'ENOENT') return fallback;
    throw error;
  }
}

export function validScope(name) {
  return typeof name === 'string' && /^[\w.-]+$/.test(name) && name !== '.' && name !== '..';
}

export function repository(directory, scope) {
  if (scope !== null && !validScope(scope)) throw new Error('invalid --scope name');
  const run = (cwd, args) => {
    try {
      return execFileSync('git', ['-c', 'core.quotepath=off', ...args], {
        cwd, encoding: 'utf8', maxBuffer: 1 << 28, input: '', stdio: 'pipe',
      });
    } catch (error) {
      if (error.status === 1 && args.includes('--no-index')) return error.stdout;
      throw error;
    }
  };
  const repo = realpathSync(run(resolve(directory), ['rev-parse', '--show-toplevel']).trimEnd());
  const git = args => run(repo, args);
  const baseState = join(resolve(repo, git(['rev-parse', '--git-dir']).trimEnd()), 'couch-review');
  const state = scope === null ? baseState : join(baseState, 'scopes', scope);
  const paths = (requested) => {
    if (scope === null) {
      if (requested) throw new Error('use --scope <name> before -- <paths...>');
      return [];
    }
    const list = requested ?? readJson(join(state, 'paths.json'), []);
    if (!Array.isArray(list) || !list.length || list.some(p => typeof p !== 'string' || !p)) {
      throw new Error('--scope needs at least one path after --');
    }
    return ['--', ...list];
  };
  return { git, repo, baseState, state, paths };
}

export function revision(git) {
  const head = git(['rev-parse', '--revs-only', 'HEAD']).trim();
  const branch = git(['branch', '--show-current']).trim() || 'HEAD';
  return { branch, head: head ? git(['rev-parse', '--short', 'HEAD']).trim() : '(unborn)', base: head || git(['hash-object', '-t', 'tree', '--stdin']).trim() };
}

export function safePath(path) {
  if (typeof path !== 'string' || !path || isAbsolute(path) || path.includes('\0')) return false;
  return path.split(sep === '\\' ? /[\\/]/ : '/').every(part => part && part !== '..' && part !== '.' && part.toLowerCase() !== '.git');
}

export function sourceFile(repo, path) {
  if (!safePath(path)) return false;
  const full = join(repo, path);
  return lstatSync(full, { throwIfNoEntry: false })?.isFile() && relative(repo, realpathSync(full)) === relative(repo, full);
}

// Git records the link text. Neither snapshots nor comment context should read
// a link target or descend into a directory symlink.
export function fileAt(repo, path) {
  if (!safePath(path)) throw new Error('invalid repository path');
  const full = join(repo, path);
  const stat = lstatSync(full, { throwIfNoEntry: false });
  if (!stat) return null;
  const parent = dirname(full);
  if (relative(repo, parent) !== relative(repo, realpathSync(parent))) return null;
  if (stat.isSymbolicLink()) return readlinkSync(full, { encoding: 'buffer' });
  if (!stat.isFile()) return null;
  return readFileSync(full);
}

export const fileHash = bytes => bytes === null ? 'D' : createHash('sha1').update(bytes).digest('hex').slice(0, 12);

// Earlier versions kept the line itself next to its path. Migrate those keys
// in memory and only write digests from now on.
export const secretKey = key => key.includes('\t') ? createHash('sha256').update(key).digest('hex') : key;
